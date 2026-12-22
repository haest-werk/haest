//! T182's acceptance tests (PLAN D106): loops in a whole conversation, on
//! a wall clock the test moves and a scripted model. A run fires through
//! the session's idle tick ([`Driven::idle_tick`]), between turns only.

use std::sync::Arc;

use haest_core::{
    LoopEvent, Message, StopReason,
    fs::MemFs,
    testing::{FakeWallClock, ScriptedProvider, text_answer, tool_answer},
};
use haest_session::Driven;
use haest_settings::{BuiltinTools, Settings};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::{
    BuildOptions, Runtime, RuntimeInputs, Slash, World, build,
    testkit::{Deny, Recorded},
};

const T0: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;

fn settings(loops: bool, model_spec: &str) -> Settings {
    Settings {
        model_spec: model_spec.into(),
        loops,
        tools: BuiltinTools {
            skill: true,
            ..BuiltinTools::NONE
        },
        ..Settings::bare("/w", "/h")
    }
}

async fn built(settings: Settings, model: &ScriptedProvider) -> Runtime<Arc<Recorded>> {
    built_on(MemFs::new(), settings, model).await
}

async fn built_on(
    fs: MemFs,
    settings: Settings,
    model: &ScriptedProvider,
) -> Runtime<Arc<Recorded>> {
    let inputs = RuntimeInputs::new(settings, World::files(fs)).with_models(model.resolver());
    build(
        inputs,
        Arc::new(Recorded::default()),
        Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap()
}

/// `/loop <args>` typed, and the turn its first run is.
async fn typed_loop(rt: &mut Runtime<Arc<Recorded>>, args: &str) {
    let Slash::Send(text) = rt
        .slash(&format!("/loop {args}"), &CancellationToken::new())
        .await
    else {
        panic!("/loop {args} sent nothing: {:?}", rt.ui().warnings());
    };
    let end = rt.human_turn(&text, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
}

/// The idle tick at `at`, then every turn it left in the inbox: how many ran.
async fn tick_at(rt: &mut Runtime<Arc<Recorded>>, wall: &FakeWallClock, at: u64) -> usize {
    wall.set(at);
    Driven::idle_tick(rt, &CancellationToken::new()).await;
    let mut ran = 0;
    while let Some(input) = rt.next_agent_turn() {
        let end = rt.run(input, &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn, "{end:?}");
        ran += 1;
    }
    ran
}

fn wakeup(delay: u64) -> haest_core::AssistantMessage {
    let input = json!({"delaySeconds": delay, "prompt": "re-check the score", "reason": "quiet"});
    tool_answer(&[("w", "ScheduleWakeup", input)])
}

/// A fixed loop is a scheduled tick: a model opted into the quiet nudge
/// (Muse) is not nudged at its text reply, and the session expects more.
#[tokio::test]
async fn a_scheduled_tick_keeps_the_quiet_nudge_away() {
    let _wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("Checked: green."), text_answer("")]);
    let mut rt = built(settings(true, "openrouter:meta/muse-ember"), &model).await;
    typed_loop(&mut rt, "5m check the deploy").await;
    assert_eq!(
        model.requests().len(),
        1,
        "nudged while a tick is scheduled"
    );
    assert!(
        Driven::expecting(&rt),
        "a host that settles waits for the tick"
    );
    rt.shut_down().await;

    // The same reply with no loop scheduled is nudged.
    let model = ScriptedProvider::new([text_answer("Checked: green."), text_answer("")]);
    let mut rt = built(settings(true, "openrouter:meta/muse-ember"), &model).await;
    let _ = rt
        .human_turn("check the deploy", &mut |_: LoopEvent| {})
        .await;
    assert_eq!(model.requests().len(), 2);
    rt.shut_down().await;
}

#[tokio::test]
async fn a_self_paced_loop_left_unscheduled_is_reminded_once_then_ended() {
    let _wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("Ran it once."), text_answer("Noted.")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "until the tests pass").await;
    assert_eq!(
        model.requests().len(),
        2,
        "one reminder, then the turn ended"
    );
    let reminded = &model.requests()[1].messages;
    assert!(
        matches!(reminded.last(), Some(Message::User(_))),
        "{reminded:?}"
    );
    assert!(
        rt.loops.as_ref().unwrap().list().is_empty(),
        "the loop ended"
    );
    assert_eq!(rt.ui().warnings().len(), 1, "the human was told");
    rt.shut_down().await;
}

#[tokio::test]
async fn schedule_wakeup_sustains_a_self_paced_loop_across_turns() {
    let wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([
        wakeup(120),
        text_answer("Score 6/10; again in 2m."),
        wakeup(60),
        text_answer("Score 7/10."),
        tool_answer(&[("s", "ScheduleWakeup", json!({"stop": true}))]),
        text_answer("Score 8/10: done."),
    ]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "loop until it scores 8/10").await;
    let loops = rt.loops.clone().unwrap();
    assert!(loops.armed());
    assert_eq!(tick_at(&mut rt, &wall, T0 + MIN).await, 0, "not due yet");
    assert_eq!(tick_at(&mut rt, &wall, T0 + 2 * MIN).await, 1);
    assert!(loops.armed(), "the run scheduled the next");
    assert_eq!(tick_at(&mut rt, &wall, T0 + 3 * MIN).await, 1);
    assert!(loops.list().is_empty(), "stop: true ended it");
    assert_eq!(model.requests().len(), 6, "no reminder anywhere");
    assert!(rt.ui().warnings().is_empty(), "{:?}", rt.ui().warnings());
    rt.shut_down().await;
}

/// A run due while a turn runs waits for the turn's end, as Claude Code's
/// jobs fire only while the session is idle; then it is a turn of its own.
#[tokio::test]
async fn a_fixed_loops_run_waits_for_the_turn_then_runs_from_the_inbox() {
    let wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([
        text_answer("First run."),
        text_answer("Busy with the human."),
        text_answer("Second run."),
    ]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "5m check the deploy").await;
    assert_eq!(rt.loops.as_ref().unwrap().next_due_in(), Some(5 * MIN));
    let tick = Driven::next_idle_tick(&rt).unwrap();
    assert!(
        tick.as_millis() <= u128::from(5 * MIN),
        "the idle tick comes by then"
    );
    wall.set(T0 + 6 * MIN);
    let _ = rt
        .human_turn("something else", &mut |_: LoopEvent| {})
        .await;
    let during = &model.requests()[1].messages;
    assert_eq!(during.len(), 3, "nothing steered in: {during:?}");
    assert_eq!(tick_at(&mut rt, &wall, T0 + 6 * MIN).await, 1);
    let run = &model.requests()[2].messages;
    assert!(matches!(run.last(), Some(Message::User(u)) if u.content.contains("check the deploy")));
    rt.shut_down().await;
}

#[tokio::test]
async fn a_loop_ends_after_its_last_run_when_its_life_is_over() {
    let wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("Run."), text_answer("Last run.")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "1d tidy the notes").await;
    assert_eq!(
        tick_at(&mut rt, &wall, T0 + crate::loops::LOOP_LIFE_MS).await,
        1
    );
    assert!(rt.loops.as_ref().unwrap().list().is_empty());
    assert!(!Driven::expecting(&rt), "nothing more to wait for");
    rt.shut_down().await;
}

#[tokio::test]
async fn clear_stops_every_loop_and_says_so() {
    let _wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("One."), text_answer("Two.")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "5m one").await;
    typed_loop(&mut rt, "two every 10 minutes").await;
    let infos = rt.ui().infos().len();
    rt.clear().await.unwrap();
    assert!(rt.loops.as_ref().unwrap().list().is_empty());
    assert!(!Driven::expecting(&rt));
    assert!(rt.ui().infos().len() > infos, "the human was told");
    rt.shut_down().await;
}

#[tokio::test]
async fn with_loops_off_loop_is_refused_and_nothing_is_offered() {
    let model = ScriptedProvider::new([text_answer("ok")]);
    let mut rt = built(settings(false, "anthropic:claude-haiku-5-5"), &model).await;
    let said = rt.slash("/loop 5m check", &CancellationToken::new()).await;
    assert_eq!(said, Slash::Done);
    assert_eq!(rt.ui().warnings().len(), 1, "refused, with the reason");
    assert!(rt.skills().list().iter().all(|s| s.name != "loop"));
    let _ = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    let tools = &model.requests()[0].tools;
    assert!(
        tools.iter().all(|t| t.name != "ScheduleWakeup"),
        "{tools:?}"
    );
    rt.shut_down().await;
}

#[tokio::test]
async fn with_loops_on_main_has_schedule_wakeup_and_the_loop_skill() {
    let model = ScriptedProvider::new([text_answer("ok")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    assert!(rt.skills().list().iter().any(|s| s.name == "loop"));
    let _ = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    let req = &model.requests()[0];
    assert!(req.tools.iter().any(|t| t.name == "ScheduleWakeup"));
    rt.shut_down().await;
}

/// L2: a run counts against `max_agent_turns`; past the cap the gate holds
/// it (and says so), a fixed loop's later runs are skipped meanwhile, and
/// the held run rides in with the human's next turn.
#[tokio::test]
async fn loop_runs_count_against_the_gate_and_ride_with_the_humans_turn() {
    let wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([
        text_answer("First."),
        text_answer("Second."),
        text_answer("Hello, and the run."),
    ]);
    let s = Settings {
        max_agent_turns: 1,
        ..settings(true, "anthropic:claude-haiku-5-5")
    };
    let mut rt = built(s, &model).await;
    typed_loop(&mut rt, "1m ping").await;
    assert_eq!(tick_at(&mut rt, &wall, T0 + MIN).await, 1, "one agent turn");
    assert_eq!(tick_at(&mut rt, &wall, T0 + 2 * MIN).await, 0, "held");
    assert_eq!(rt.inbox().held(), 1);
    assert!(!rt.ui().warnings().is_empty(), "the gate said it holds");
    tick_at(&mut rt, &wall, T0 + 3 * MIN).await;
    assert_eq!(rt.inbox().held(), 1, "skipped while held, not piled up");
    let _ = rt.human_turn("hi", &mut |_: LoopEvent| {}).await;
    assert_eq!(rt.inbox().held(), 0);
    let landed = (model.requests()[2].messages.iter().skip(4))
        .any(|m| matches!(m, Message::User(u) if u.content.contains("ping")));
    assert!(landed, "the held run landed with the human's message");
    rt.shut_down().await;
}

#[tokio::test]
async fn loop_lists_and_stops_and_only_a_longer_stop_is_a_prompt() {
    let _wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("One."), wakeup(60), text_answer("Watching.")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    let cancel = CancellationToken::new();
    typed_loop(&mut rt, "5m one").await;
    let loops = rt.loops.clone().unwrap();
    let id = loops.list()[0].id.clone();

    assert_eq!(rt.slash("/loop", &cancel).await, Slash::Done);
    assert!(
        rt.ui().infos().last().is_some_and(|i| i.contains(&id)),
        "listed"
    );
    assert_eq!(rt.slash("/loop stop", &cancel).await, Slash::Done);
    assert_eq!(rt.ui().warnings().len(), 1, "usage, nothing started");
    assert_eq!(rt.slash("/loop stop loop-99", &cancel).await, Slash::Done);
    assert_eq!(rt.ui().warnings().len(), 2, "no such loop");
    assert_eq!(rt.slash("/loop stop loop1", &cancel).await, Slash::Done);
    assert_eq!(rt.ui().warnings().len(), 3, "a typo starts nothing");
    assert_eq!(loops.list()[0].id, id, "and stops nothing");
    assert_eq!(loops.list().len(), 1);

    // `stop` and a sentence: a self-paced loop on that prompt.
    typed_loop(&mut rt, "stop the server when it idles").await;
    assert_eq!(loops.list().len(), 2);
    assert_eq!(
        rt.slash(&format!("/loop stop {id}"), &cancel).await,
        Slash::Done
    );
    assert_eq!(loops.list().len(), 1);
    rt.shut_down().await;
}

/// With loops off, `/loop` is anyone's: a skill file of that name runs.
#[tokio::test]
async fn with_loops_off_a_loop_skill_file_takes_the_command() {
    let fs = MemFs::from_files([(
        "/h/.claude/skills/loop/SKILL.md",
        "---\nname: loop\ndescription: my own loop\n---\n\nMy own loop body.\n",
    )]);
    let s = Settings {
        skills: haest_core::skills::SkillSources::ALL,
        ..settings(false, "anthropic:claude-haiku-5-5")
    };
    let model = ScriptedProvider::new([]);
    let mut rt = built_on(fs, s, &model).await;
    let said = rt.slash("/loop 5m check", &CancellationToken::new()).await;
    assert!(
        matches!(&said, Slash::Send(text) if text.contains("My own loop body")),
        "{said:?}"
    );
    assert!(rt.ui().warnings().is_empty(), "{:?}", rt.ui().warnings());
    rt.shut_down().await;
}

/// A run whose turn fails (here the provider has nothing left to say) was
/// still read: the loop's next slot runs, it is not skipped as unread.
#[tokio::test]
async fn a_fixed_loop_runs_on_after_a_run_whose_turn_failed() {
    let wall = FakeWallClock::install(T0);
    let model = ScriptedProvider::new([text_answer("First.")]);
    let mut rt = built(settings(true, "anthropic:claude-haiku-5-5"), &model).await;
    typed_loop(&mut rt, "1m ping").await;
    let loops = rt.loops.clone().unwrap();
    for (slot, runs) in [(1, 2), (2, 3)] {
        wall.set(T0 + slot * MIN);
        Driven::idle_tick(&mut rt, &CancellationToken::new()).await;
        while let Some(input) = rt.next_agent_turn() {
            let end = rt.run(input, &mut |_: LoopEvent| {}).await;
            assert_eq!(end.stop_reason, StopReason::Error, "{end:?}");
        }
        assert_eq!(loops.list()[0].runs, runs, "slot {slot}");
    }
    rt.shut_down().await;
}

#[cfg(feature = "durable")]
mod kept;
