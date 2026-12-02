use haest::{
    config::{Loaded, Loader},
    core::fs::MemFs,
    settings::Settings,
};

use super::*;

/// Bare settings in `/w` with these flags.
async fn load(flags: &[(&str, &str)]) -> Loaded {
    let flags: Vec<(String, String)> = flags
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Loader::new(Settings::bare("/w", "/h"))
        .flags(flags)
        .load(&MemFs::new())
        .await
        .unwrap()
}

/// The sandbox keeps its edits in memory, where nothing attached could
/// apply them: a background session refuses it.
#[tokio::test]
async fn a_background_session_refuses_the_sandbox() {
    let mut sandbox = load(&[]).await;
    assert_eq!(fit(&mut sandbox), Err(NEEDS_REAL));
    let mut real = load(&[("workspace", "real")]).await;
    assert_eq!(fit(&mut real), Ok(()));
}

/// Nobody may be attached when an approval is asked: it waits for whoever
/// attaches, unless the human set `timeouts`, whose `ask` then holds.
#[tokio::test]
async fn its_approvals_wait_for_whoever_attaches_unless_timeouts_was_set() {
    let mut waits = load(&[("workspace", "real")]).await;
    fit(&mut waits).unwrap();
    assert_eq!(waits.config.settings.timeouts.ask, Duration::MAX);

    let mut set = load(&[("workspace", "real"), ("timeouts", "{ ask = \"2m\" }")]).await;
    fit(&mut set).unwrap();
    assert_eq!(set.config.settings.timeouts.ask, Duration::from_secs(120));
}

#[test]
fn a_short_id_is_the_first_eight_characters_or_all_of_a_shorter_one() {
    assert_eq!(short("0123456789abcdef"), "01234567");
    assert_eq!(short("abc"), "abc");
}
