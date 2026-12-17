//! `/alias` and `/unalias`: the model aliases shown, and the user's own set
//! or taken away, for every agent of the conversation at once and in the
//! user's config.toml (`[model_aliases]`), so the next run has them too.

use std::path::PathBuf;

use haest_core::error::report;
use haest_providers::ModelAliases;

use crate::{
    Runtime, Ui,
    alias_file::{AliasFile, AliasFileError},
};

/// What `/alias` with a bad line says.
const USAGE: &str = "Usage: /alias (list them), /alias <name> (show one), /alias <name> <provider:model> [<provider:model> ...] (set one, best first)";

/// `/alias`: every alias and what it runs on now; `/alias <name>`: one and
/// its specs; `/alias <name> <spec>...`: set it, and save it.
pub(crate) async fn alias<U: Ui>(rt: &Runtime<U>, args: &str) {
    let mut words = args.split_whitespace();
    let Some(name) = words.next() else {
        return rt.hooks().info(&listed(rt));
    };
    let specs: Vec<String> = words.map(str::to_owned).collect();
    if specs.is_empty() {
        return match rt.model_aliases().alias(name) {
            Some(_) => rt.hooks().info(&shown(rt, name)),
            None => rt.hooks().error(&format!("No alias \"{name}\". {USAGE}")),
        };
    }
    if let Err(e) = rt.model_aliases().set_alias(name, specs.iter().cloned()) {
        return rt.hooks().error(&format!("Alias not set: {e}"));
    }
    let saved = save(rt, name, Some(&specs)).await;
    let now = shown(rt, name);
    match saved {
        Ok((path, _)) => rt
            .hooks()
            .info(&format!("{now}\nSaved in {}.", path.display())),
        Err(e) => rt
            .hooks()
            .warn(&format!("{now}\nSet for this conversation, not saved: {e}")),
    }
}

/// `/unalias <name>`: the alias taken away, here and in config.toml.
pub(crate) async fn unalias<U: Ui>(rt: &Runtime<U>, args: &str) {
    let name = args.trim();
    if name.is_empty() {
        return rt
            .hooks()
            .error("Usage: /unalias <name>: takes away an alias you set.");
    }
    if !rt.model_aliases().remove_alias(name) {
        return rt
            .hooks()
            .error(&format!("No alias \"{name}\" to take away."));
    }
    match save(rt, name, None).await {
        Ok((path, true)) => rt.hooks().info(&format!(
            "Alias \"{name}\" taken away, and from {}.",
            path.display()
        )),
        Ok((path, false)) => rt.hooks().warn(&format!(
            "Alias \"{name}\" taken away for this conversation; {} does not set it, so whatever does (a project's .haest/config.toml, HAEST_MODEL_ALIASES, --model-aliases) brings it back next run.",
            path.display()
        )),
        Err(e) => rt.hooks().warn(&format!(
            "Alias \"{name}\" taken away for this conversation only, not saved: {e}"
        )),
    }
}

/// What `name` runs on now, on the provider main is on where it serves it.
fn now<U: Ui>(rt: &Runtime<U>, name: &str) -> String {
    let models = rt.agent().deps().shared().models();
    match ModelAliases::runs_on(models.as_ref(), name, Some(rt.agent().model_spec())) {
        Ok(spec) => spec,
        Err(e) => format!("- {}", report(&e)),
    }
}

/// Every alias, a line each: what it runs on now. None: how to get some.
fn listed<U: Ui>(rt: &Runtime<U>) -> String {
    if rt.model_aliases().aliases().is_empty() {
        return format!(
            "No model aliases. `haest models aliases --adopt` adds the ones haest proposes; {USAGE}"
        );
    }
    let models = rt.agent().deps().shared().models();
    let resolved = (rt.model_aliases()).resolved(models.as_ref(), Some(rt.agent().model_spec()));
    format!("Model aliases, and what each runs on now:\n{resolved}")
}

/// One alias: what it runs on now, then every spec it may stand for.
fn shown<U: Ui>(rt: &Runtime<U>, name: &str) -> String {
    let Some(alias) = rt.model_aliases().alias(name) else {
        return format!("No alias \"{name}\".");
    };
    format!(
        "Alias \"{name}\": {}\n  best first: {}",
        now(rt, name),
        alias.specs().join(", ")
    )
}

/// `name` set to `specs` (None: taken away) in the user's config.toml
/// the host named ([`with_alias_file`](crate::RuntimeInputs::with_alias_file)),
/// everything else in it kept as written; the file's path, and whether it
/// had `name` before.
async fn save<U: Ui>(
    rt: &Runtime<U>,
    name: &str,
    specs: Option<&[String]>,
) -> Result<(PathBuf, bool), String> {
    let path = (rt.alias_file.clone()).ok_or("this host keeps no config file for them")?;
    let shown = |e: AliasFileError| match e {
        AliasFileError::NotToml { .. } | AliasFileError::NotATable => {
            format!("{}: {}", path.display(), report(&e))
        }
        e => report(&e),
    };
    let fs = rt.fs.as_ref();
    let mut file = AliasFile::read(fs, &path).await.map_err(shown)?;
    let had = match specs {
        Some(specs) => file.set_specs(name, specs),
        None => file.remove(name),
    };
    file.write(fs, &path).await.map_err(shown)?;
    Ok((path, had))
}
