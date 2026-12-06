//! What else changes the history the file must hold: a mod's `model.before`
//! (the file is written after it), and a resume (the meter counts the
//! session's earlier calls and its time).

use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use haest_core::{
    Agent, LoopEvent, Message,
    error::BoxError,
    testing::{FakeWallClock, text_answer, tool_answer},
};
use haest_mods::{Mod, ModEnv, Step};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{haest_notes, on_disk, on_disk_with, users, write_command};
use crate::{BuildOptions, Resume};

/// A host mod that rewrites the first message in its first `model.before`.
#[derive(Default)]
struct Rewrites(AtomicBool);

#[async_trait]
impl Mod for Rewrites {
    fn name(&self) -> &str {
        "rewrites"
    }
    async fn model_before(
        &self,
        agent: &mut Agent,
        _: &CancellationToken,
        _: &ModEnv,
    ) -> Result<Step, BoxError> {
        if !self.0.swap(true, Ordering::Relaxed) {
            let mut history = agent.history().to_vec();
            history[0] = Message::user("the task, as the mod put it");
            agent.replace_history(history);
        }
        Ok(Step::Pass)
    }
}

/// Regression: the file was written before the mods ran, so it missed
/// their change, and the model's edit of it was refused as one of a
/// history since replaced.
#[tokio::test]
async fn the_file_holds_what_a_mod_changed_and_an_edit_of_it_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let with_mod = |inputs: crate::RuntimeInputs| inputs.with_mod(Rewrites::default());
    let (mut rt, model, file) = on_disk_with(dir.path(), with_mod, BuildOptions::default()).await;
    let command = write_command(&file, &users(&["the task, shortened"]));
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({ "command": command }),
    )]));
    model.push(text_answer("done"));

    let outcome = rt.human_turn("the task", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");
    let asked = model.requests();
    assert_eq!(
        asked[0].messages,
        [Message::user("the task, as the mod put it")]
    );
    assert_eq!(asked[1].messages[0], Message::user("the task, shortened"));
    assert_eq!(super::held(&file), asked[1].messages);
}

/// The meter's steps and tokens are the conversation's after a resume, as
/// its cost is.
#[tokio::test]
async fn after_a_resume_the_meter_counts_the_sessions_earlier_calls() {
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, _) = on_disk(dir.path()).await;
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({"command": "true"}),
    )]));
    model.push(text_answer("done"));
    let first = rt.human_turn("one", &mut |_: LoopEvent| {}).await;
    assert_eq!(first.error, None, "{first:?}");
    rt.hooks().flush().await;
    let id = rt.session_id();
    drop(rt);

    let resume = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let (mut rt, model, _) = on_disk_with(dir.path(), |i| i, resume).await;
    model.push(tool_answer(&[(
        "call-2",
        "Bash",
        json!({"command": "true"}),
    )]));
    model.push(text_answer("done"));
    let second = rt.human_turn("two", &mut |_: LoopEvent| {}).await;
    assert_eq!(second.error, None, "{second:?}");

    let sent = &model.requests()[1].messages;
    let said = haest_notes(sent);
    let meter = said.last().expect("the meter's line");
    let numbers: Vec<f64> = (meter.split(|c: char| !c.is_ascii_digit() && c != '.'))
        .filter_map(|w| w.trim_matches('.').parse().ok())
        .collect();
    assert_eq!(numbers.first(), Some(&3.0), "the third call: {meter}");
    // Three answers, ten tokens in each.
    assert!(numbers.contains(&30.0), "{meter}");
}

/// Regression: the time elapsed counted from the process's start while the
/// steps and tokens were the conversation's.
#[tokio::test]
async fn after_a_resume_the_meters_time_counts_from_the_sessions_start() {
    const START: u64 = 1_800_000_000_000;
    let wall = FakeWallClock::install(START);
    let dir = tempfile::tempdir().unwrap();
    let (mut rt, model, _) = on_disk(dir.path()).await;
    model.push(text_answer("done"));
    let first = rt.human_turn("one", &mut |_: LoopEvent| {}).await;
    assert_eq!(first.error, None, "{first:?}");
    let id = rt.session_id();
    drop(rt);

    wall.set(START + 10 * 60_000);
    let resume = BuildOptions {
        resume: Resume::Id(id),
        ..BuildOptions::default()
    };
    let (mut rt, model, _) = on_disk_with(dir.path(), |i| i, resume).await;
    model.push(tool_answer(&[(
        "call-1",
        "Bash",
        json!({"command": "true"}),
    )]));
    model.push(text_answer("done"));
    let second = rt.human_turn("two", &mut |_: LoopEvent| {}).await;
    assert_eq!(second.error, None, "{second:?}");

    let sent = &model.requests()[1].messages;
    let meter = *haest_notes(sent).last().expect("the meter's line");
    assert!(meter.ends_with("| 10.0 min elapsed"), "{meter}");
}
