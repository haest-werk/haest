//! [`runtime_inputs`]: what the loader read, as the runtime's inputs.

use crate::{
    config::{Loaded, Loader},
    core::fs::MemFs,
    runtime_inputs,
    settings::Settings,
};

const USER_FILE: &str = "/h/.config/haest/config.toml";

/// What the user's file `file` and the flags `flags` load to, in `/w`.
async fn loaded(file: &str, flags: &[(&str, &str)]) -> Loaded {
    let flags = flags.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    let fs = MemFs::from_files([(USER_FILE, file.as_bytes())]);
    Loader::new(Settings::bare("/w", "/h"))
        .user_file()
        .profile()
        .flags(flags.collect::<Vec<_>>())
        .load(&fs)
        .await
        .unwrap()
}

/// The start-up warning that `summarized` shows nothing without an effort
/// is for a human who asked for it by name (a flag, a file, their own
/// profile table), never for one who named the built-in `full` profile:
/// on `openai:` with no effort it would say so at every start, and taking
/// its advice sends an unverified organization into a 400 (PLAN.md D89).
#[tokio::test]
async fn a_summary_only_a_built_in_profile_asked_for_is_not_warned_about() {
    let full = [("profile", "full")];
    let warns = async |file: &str, flags: &[(&str, &str)]| {
        runtime_inputs(loaded(file, flags).await).thinking_summary_warning()
    };
    assert!(!warns("", &full).await);
    let by_flag = [("profile", "full"), ("thinking_display", "summarized")];
    assert!(warns("", &by_flag).await);
    let table = "[profiles.full]\nthinking_display = \"summarized\"";
    assert!(warns(table, &full).await);
    assert!(warns("thinking_display = \"summarized\"", &[]).await);
}
