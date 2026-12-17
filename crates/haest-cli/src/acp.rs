//! `haest acp`: haest as an Agent Client Protocol agent, an editor (Zed's
//! agent panel, JetBrains, any ACP client) driving it over stdin and stdout.
//! Each session the editor opens is a conversation over haest's own files
//! for the directory it names, loaded as `haest` would load them there, with
//! this command's flags and environment.

use std::{collections::HashMap, path::PathBuf, process::ExitCode, sync::OnceLock};

use async_trait::async_trait;
use haest::{
    acp::{AcpAgent, Conversations, Setup},
    config::{Keys, Loaded, Loader},
    core::error::{BoxError, report},
    runtime::RuntimeInputs,
    settings::Settings,
    workspace::RealFs,
};

use crate::{front::Front, say::errln};

/// haest's files, loaded for the directory each session names.
struct HaestFiles {
    home: String,
    env: HashMap<String, String>,
    /// The setting flags, `(key, raw)`: they win over the files there.
    flags: Vec<(String, String)>,
    /// The keys the first load read from `env`, which every session asks:
    /// a key's command runs once for all of them, not once a session.
    keys: OnceLock<Keys>,
}

impl HaestFiles {
    fn new(home: String, env: HashMap<String, String>, flags: Vec<(String, String)>) -> Self {
        Self {
            home,
            env,
            flags,
            keys: OnceLock::new(),
        }
    }

    async fn load(&self, cwd: PathBuf) -> Result<Loaded, haest::config::ConfigError> {
        let defaults = Settings::bare(cwd, &self.home);
        let mut loaded = Loader::standard(defaults, self.env.clone(), self.flags.clone())
            .load(&RealFs)
            .await?;
        loaded.keys = self.keys.get_or_init(|| loaded.keys.clone()).clone();
        Ok(loaded)
    }
}

/// What the loader noted (a setting it skipped, a file it could not read) on
/// stderr: stdout is the protocol's, and an editor keeps stderr in its log.
fn note(loaded: &Loaded) {
    for n in &loaded.notes {
        errln!("haest: {}", crate::render::inert(n));
    }
}

#[async_trait]
impl Conversations for HaestFiles {
    async fn inputs(&self, setup: &Setup) -> Result<RuntimeInputs, BoxError> {
        let mut loaded = self.load(setup.cwd.clone()).await?;
        note(&loaded);
        Front::Acp.anvil(&mut loaded.config.settings);
        // The client offers haest's slash commands (haest-acp's list).
        let remedies = crate::remedy::remedies(true, loaded.resolved.clone());
        Ok(crate::job::with_wrapper(haest::runtime_inputs(loaded)).with_remedies(remedies))
    }
}

/// Serve the editor on stdin and stdout until it closes them. The flags and
/// files are loaded once first, for `cwd`, so a bad one fails here and not in
/// the editor's first session.
pub(crate) async fn serve(
    env: HashMap<String, String>,
    flags: Vec<(String, String)>,
    cwd: PathBuf,
    home: String,
) -> ExitCode {
    let files = HaestFiles::new(home, env, flags);
    if let Err(e) = files.load(cwd.clone()).await {
        return crate::fail(2, crate::load_failed(e));
    }
    // An editor that closes its agent with SIGTERM ends the tools and the
    // MCP servers too.
    crate::signals::watch();
    match AcpAgent::new(files, cwd).serve_stdio().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => crate::fail(1, report(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sessions an editor opens ask the same keys: a key's command runs
    /// once for all of them, not once a session (a touch each, and a hung
    /// vault asked again by every session).
    #[tokio::test]
    async fn every_session_shares_one_run_of_a_keys_command() {
        let home = tempfile::tempdir().unwrap();
        let runs = home.path().join("runs");
        let command = format!("echo run >> '{}'; echo k", runs.display());
        let env = HashMap::from([("X_KEY_COMMAND".to_string(), command)]);
        let files = HaestFiles::new(home.path().display().to_string(), env, Vec::new());
        for _session in 0..2 {
            let loaded = files.load(home.path().to_path_buf()).await.unwrap();
            assert_eq!(loaded.keys.key("X_KEY").as_deref(), Some("k"));
        }
        let ran = std::fs::read_to_string(&runs).unwrap();
        assert_eq!(ran.lines().count(), 1, "the command ran per session");
    }
}
