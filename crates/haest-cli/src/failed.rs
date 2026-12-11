//! What a run that cannot start tells the human: a failed load or build,
//! with what to do about it.

use haest::{
    config::ConfigError,
    core::{ModelError, error::report},
    runtime::{BuildError, SessionFileError, WorkspaceError},
};

/// What a failed build tells the human; a model it cannot use (main's or the
/// subagents') says what to do about it, and a model or a session that is
/// not there says where to find another.
pub(crate) fn build_failed(e: BuildError) -> String {
    match &e {
        BuildError::Model(m) => fix_model(m, &report(&e), "another model with -m"),
        BuildError::SubagentModel { source, .. } => fix_model(
            source,
            &report(&e),
            "another subagent model with --subagent-model",
        ),
        BuildError::SessionFile(s @ SessionFileError::NotFound { .. }) => {
            format!("{s} (haest sessions lists them)")
        }
        BuildError::Workspace(w @ WorkspaceError::DurableSandbox) => format!("{w} (-w real)"),
        _ => report(&e),
    }
}

/// `said`, then what to do about a model haest cannot use: set its key
/// only when one is missing, else fix the provider or `pick` another.
fn fix_model(e: &ModelError, said: &str, pick: &str) -> String {
    let next = match e {
        ModelError::MissingKey { key, .. } => format!(
            "Set its key (HAEST_{key} or {key}, or a command that prints it in HAEST_{key}_COMMAND or {key}_COMMAND), or pick"
        ),
        ModelError::Unavailable { .. } => "Fix the provider's configuration, or pick".into(),
        _ => "Pick".into(),
    };
    format!("{said}. {next} {pick} (haest models lists them).")
}

/// What a failed load tells the human; a setting there is none of says
/// where they are listed: `--help`, which reads no config (`haest settings`
/// loads it, so it fails the same way).
pub(crate) fn load_failed(e: ConfigError) -> String {
    match e {
        e @ ConfigError::UnknownSetting { .. } => format!("{e} (haest --help lists them)"),
        e => report(&e),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// The runtime names no command; the CLI says where its sessions are listed.
    #[test]
    fn a_session_that_is_not_there_points_at_haest_sessions() {
        let e = BuildError::SessionFile(SessionFileError::NotFound { id: "abc".into() });
        let said = build_failed(e);
        assert!(
            said.contains("abc") && said.contains("haest sessions"),
            "{said}"
        );
    }

    /// Each model error ends with what to do about it: a key only when one
    /// is missing. A refused base URL said "Set its key" with the key set.
    #[test]
    fn a_model_that_cannot_be_used_says_what_to_do_about_it() {
        let unavailable = ModelError::Unavailable {
            provider: "anthropic".into(),
            source: "its base URL has an @ past its host".into(),
        };
        let said = build_failed(BuildError::Model(unavailable));
        assert!(!said.contains("key"), "{said}");
        assert!(
            said.contains("@ past its host") && said.contains("Fix the provider's configuration"),
            "{said}"
        );
        let missing = ModelError::MissingKey {
            provider: "anthropic".into(),
            key: "ANTHROPIC_API_KEY".into(),
        };
        let said = build_failed(BuildError::Model(missing));
        assert!(said.contains("Set its key"), "{said}");
        // It names the places the key is looked for, haest's own first.
        let places = [
            "HAEST_ANTHROPIC_API_KEY ",
            "HAEST_ANTHROPIC_API_KEY_COMMAND",
            " ANTHROPIC_API_KEY_COMMAND",
        ];
        let at: Vec<Option<usize>> = places.iter().map(|p| said.find(p)).collect();
        assert!(at.iter().all(Option::is_some), "{said}");
        assert!(at[0] < at[1], "{said}");
        let unknown = ModelError::UnknownProvider {
            provider: "nope".into(),
            known: vec!["anthropic".into()],
        };
        let said = build_failed(BuildError::Model(unknown));
        assert!(!said.contains("key"), "{said}");
        assert!(said.contains("haest models lists them"), "{said}");
    }

    /// A subagent model haest cannot use names its spec and the flag that
    /// picks another, with the same key advice main's model gets.
    #[test]
    fn a_subagent_model_that_cannot_be_used_points_at_its_own_flag() {
        let source = ModelError::MissingKey {
            provider: "openrouter".into(),
            key: "OPENROUTER_API_KEY".into(),
        };
        let spec = "openrouter:anthropic/claude-haiku-5.5".to_string();
        let said = build_failed(BuildError::SubagentModel { spec, source });
        assert!(
            said.contains("openrouter:anthropic/claude-haiku-5.5"),
            "{said}"
        );
        // The key advice, which the error's own text never prints.
        assert!(said.contains("HAEST_OPENROUTER_API_KEY_COMMAND"), "{said}");
        assert!(said.contains("--subagent-model"), "{said}");
        assert!(!said.contains("-m "), "{said}");
    }

    /// A cause under the error is part of the line.
    #[test]
    fn a_failed_build_reports_every_cause() {
        let source = std::io::Error::other("disk full");
        let path = PathBuf::from("/d/sessions/x.jsonl");
        let e = BuildError::SessionFile(SessionFileError::Create { path, source });
        assert!(build_failed(e).ends_with("x.jsonl: disk full"));
    }
}
