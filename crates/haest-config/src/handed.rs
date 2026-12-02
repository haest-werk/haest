//! What the loader reads beside the settings, for the runtime to be handed:
//! the environment a child process gets, OpenRouter's routing, the project's
//! MCP servers. The runtime reads none of it itself.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[cfg(feature = "mcp")]
use haest_core::error::report;
use haest_core::{
    __private::{expand_vars, unset_note},
    ChildEnv,
    fs::Fs,
};
#[cfg(feature = "mcp")]
use haest_mcp::{
    McpServerConfig, ProjectMcp, load_mcp_config_file, load_project_mcp_config, project_mcp_path,
};
use haest_providers::{RoutingScopes, parse_routing};

#[cfg(feature = "mcp")]
use crate::value::absolute;
use crate::{
    fields::{CORE_VARS, EnvPassthrough},
    source::Source,
};

/// What a process haest starts gets of `env`, by `env_passthrough`.
pub(crate) fn child_env(policy: EnvPassthrough, env: &HashMap<String, String>) -> ChildEnv {
    let mut vars: Vec<(String, String)> = match policy {
        EnvPassthrough::None => Vec::new(),
        EnvPassthrough::Core => CORE_VARS
            .iter()
            .filter_map(|k| env.get(*k).map(|v| (k.to_string(), v.clone())))
            .collect(),
        EnvPassthrough::All => env.clone().into_iter().collect(),
    };
    vars.sort();
    ChildEnv::new(vars)
}

/// `env`'s variables, each `${NAME}` filled in from haest's `env`. One that
/// names a variable with no value and no default is not passed: a note says so.
pub(crate) fn passed_env(
    vars: &BTreeMap<String, String>,
    env: &HashMap<String, String>,
    notes: &mut Vec<String>,
) -> ChildEnv {
    let lookup = |name: &str| env.get(name).cloned();
    vars.iter()
        .filter_map(|(name, written)| {
            let (value, unset) = expand_vars(written, &lookup);
            if unset.is_empty() {
                return Some((name.clone(), value));
            }
            notes.push(format!("env {name} {}: not passed", unset_note(&unset)));
            None
        })
        .collect()
}

/// `provider_routing`, parsed. Malformed: a note naming where it came from,
/// and no routing.
pub(crate) fn routing(
    raw: Option<&str>,
    from: &Source,
    notes: &mut Vec<String>,
) -> Option<RoutingScopes> {
    parse_routing(raw?).unwrap_or_else(|e| {
        notes.push(format!(
            "provider_routing ({from}) is not valid JSON, ignoring it: {e}"
        ));
        None
    })
}

/// The note for a project's `path`, skipped: `root` is not in trusted_dirs.
pub(crate) fn untrusted(path: &Path, root: &Path) -> String {
    format!(
        "Skipped {}: {} is not in trusted_dirs.",
        path.display(),
        root.display()
    )
}

/// [`untrusted`]'s note, when there is a `path` to skip.
async fn note_untrusted(fs: &dyn Fs, path: &Path, root: &Path, notes: &mut Vec<String>) {
    if fs.exists(path).await {
        notes.push(untrusted(path, root));
    }
}

/// The MCP servers a run starts: each `mcp_config` file's, in order (named on
/// purpose, so read whatever `mcp` and trust say), then the project's
/// `.mcp.json` with `mcp` on in a trusted dir; `${NAME}`s filled in from
/// `env`. A name is the first source's: a later server of that name is
/// skipped, with a note.
#[cfg(feature = "mcp")]
pub(crate) async fn mcp_servers(
    fs: &dyn Fs,
    config: &crate::Config,
    trusted: bool,
    env: &HashMap<String, String>,
    notes: &mut Vec<String>,
) -> Vec<McpServerConfig> {
    let (cwd, home) = (&config.settings.cwd, &config.settings.home);
    let vars = |name: &str| env.get(name).cloned();
    let mut servers: Vec<McpServerConfig> = Vec::new();
    for written in &config.mcp_config {
        let path = absolute(written, cwd, home);
        match load_mcp_config_file(fs, &path, cwd, vars).await {
            Ok(named) => add_servers(&mut servers, named, notes),
            Err(e) => notes.push(format!("mcp_config not loaded: {}", report(&e))),
        }
    }
    if !config.mcp {
        return servers;
    }
    if !trusted {
        note_untrusted(fs, &project_mcp_path(cwd), cwd, notes).await;
        return servers;
    }
    match load_project_mcp_config(fs, cwd, vars).await {
        Ok(project) => add_servers(&mut servers, project, notes),
        Err(e) => notes.push(format!(".mcp.json not loaded: {}", report(&e))),
    }
    servers
}

/// `found`'s servers after `servers`, but one whose name is taken; its notes,
/// and one for each server skipped.
#[cfg(feature = "mcp")]
fn add_servers(servers: &mut Vec<McpServerConfig>, found: ProjectMcp, notes: &mut Vec<String>) {
    notes.extend(found.notes);
    for server in found.servers {
        if servers.iter().any(|s| s.name == server.name) {
            notes.push(format!(
                "MCP server \"{}\" is listed twice: the first one starts, the later one is skipped.",
                server.name
            ));
        } else {
            servers.push(server);
        }
    }
}

/// The note for `mcp` or `mcp_config` set in a loader built without its
/// `mcp` feature: no MCP config is read, so the human hears why the servers
/// are missing.
#[cfg(not(feature = "mcp"))]
pub(crate) fn no_mcp(config: &crate::Config, notes: &mut Vec<String>) {
    if config.mcp || !config.mcp_config.is_empty() {
        notes.push(
            "mcp or mcp_config is set, but this loader is built without its `mcp` feature: no MCP config is read."
                .to_owned(),
        );
    }
}

/// `project_mods` off outside a trusted dir (they are the repo's code).
pub(crate) async fn gate_project_mods(
    fs: &dyn Fs,
    cwd: &Path,
    project_mods: &mut bool,
    trusted: bool,
    notes: &mut Vec<String>,
) {
    if !*project_mods || trusted {
        return;
    }
    *project_mods = false;
    note_untrusted(fs, &cwd.join(".haest/mods"), cwd, notes).await;
}
