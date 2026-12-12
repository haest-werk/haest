//! EXPERIMENTAL waits in durable turns (haest-durable's Wait tool): offered
//! only when turns are durable; a turn that waits ends waiting, and goes on,
//! in this process or after a restart, when its time comes, when its event
//! is sent (with its payload), or early when a message comes in. The
//! review's edges: a compaction while it waits (compaction.rs), an alarm
//! that rings before its time (alarm.rs), the events sent to it
//! (events.rs), one sent while the disk is full (full_disk.rs), a wake the
//! session file shows otherwise than its write reported (read_back.rs),
//! what a wake reads before it writes (sync.rs), a rewind while it waits
//! (rewind.rs), a record a newer haest wrote to it (newer.rs).

use std::{sync::Arc, time::Duration};

use haest_core::{
    LoopEvent, Message, ProviderRequest, StopReason,
    fs::MemFs,
    testing::{FakeWallClock, ScriptedProvider, text_answer, tool_answer},
};
use haest_settings::Settings;
use serde_json::{Value, json};

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, WakeError, World, build,
    testkit::{Deny, Recorded},
};

mod alarm;
mod compaction;
mod events;
mod fills;
mod full_disk;
mod newer;
mod read_back;
mod rewind;
mod sync;

/// Where the wall clock starts in a test that moves it itself
/// ([`FakeWallClock`]): one whose check is "not before its time" cannot
/// leave that to real time, which a loaded machine spends in a blink.
const START_MS: u64 = 1_800_000_000_000;

/// Durable turns, no tool but Wait, sessions under `/data`.
pub(super) fn durable() -> Settings {
    Settings {
        durable: true,
        approvals: false,
        data_dir: "/data".into(),
        ..Settings::bare("/w", "/h")
    }
}

/// A conversation over `fs` whose model answers from `model`.
pub(super) async fn built(
    fs: &Arc<MemFs>,
    settings: Settings,
    model: &ScriptedProvider,
    resume: Resume,
) -> Runtime<Recorded> {
    let inputs = RuntimeInputs::new(settings, World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Recorded::default(), Deny, opts)
        .await
        .unwrap()
}

/// The model calls Wait with `input`.
pub(super) fn waits(input: Value) -> ScriptedProvider {
    ScriptedProvider::new([tool_answer(&[("w1", "Wait", input)])])
}

/// What the Wait call's result says in `request`, the last message: the
/// wait is over (a wait that goes on leaves its call open), and it is not
/// an error.
pub(super) fn wait_result(request: &ProviderRequest) -> String {
    match request.messages.last() {
        Some(Message::Tool(r)) if r.tool_name == "Wait" && !r.is_error => r.content.clone(),
        other => panic!("the Wait call's answer last: {other:?}"),
    }
}

/// A turn that waits, and how it ended: its events say so too.
pub(super) async fn turn_that_waits(rt: &mut Runtime<Recorded>) {
    let mut ends = Vec::new();
    let end = rt
        .human_turn("wait for it", &mut |e: LoopEvent| {
            if let LoopEvent::TurnEnd { stop_reason, .. } = e {
                ends.push(stop_reason);
            }
        })
        .await;
    assert_eq!(end.stop_reason, StopReason::Waiting, "{end:?}");
    assert_eq!(ends, [StopReason::Waiting]);
    rt.hooks().flush().await;
}

#[tokio::test]
async fn wait_is_offered_only_when_turns_are_durable() {
    for on in [true, false] {
        let fs = Arc::new(MemFs::new());
        let model = ScriptedProvider::new([text_answer("hi")]);
        let settings = Settings {
            durable: on,
            ..durable()
        };
        let mut rt = built(&fs, settings, &model, Resume::New).await;
        let end = rt.human_turn("hello", &mut |_: LoopEvent| {}).await;
        assert_eq!(end.stop_reason, StopReason::EndTurn);
        let tools: Vec<String> = model.requests()[0]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect();
        assert_eq!(
            tools.iter().any(|t| t == "Wait"),
            on,
            "durable {on}: {tools:?}"
        );
        if !on {
            let refused = rt.wake("go", Value::Null).await;
            assert!(matches!(refused, Err(WakeError::Off)), "{refused:?}");
            assert!(rt.waiting().is_none());
        }
    }
}

#[tokio::test]
async fn a_wait_survives_a_restart_and_goes_on_once_its_time_comes() {
    let wall = FakeWallClock::install(START_MS);
    let fs = Arc::new(MemFs::new());
    let first = waits(json!({"seconds": 0.4, "reason": "the build"}));
    let mut rt = built(&fs, durable(), &first, Resume::New).await;
    let id = rt.session_id();
    turn_that_waits(&mut rt).await;
    let waiting = rt.waiting().cloned().expect("it waits");
    assert_eq!(
        (waiting.reason.as_str(), waiting.event.as_deref()),
        ("the build", None)
    );
    drop(rt);

    // A restart before its time: it still waits, and nothing runs yet.
    let second = ScriptedProvider::new([text_answer("built")]);
    let mut rt = built(&fs, durable(), &second, Resume::Id(id)).await;
    assert_eq!(
        rt.waiting().map(|w| w.run.clone()),
        Some(waiting.run.clone())
    );
    assert_eq!(rt.next_agent_turn(), None, "its time has not come");
    wall.set(START_MS + 400);
    tokio::time::timeout(Duration::from_secs(5), rt.alarm())
        .await
        .expect("the alarm rings once its time comes");
    let input = rt.next_agent_turn().expect("the turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!((end.stop_reason, end.error), (StopReason::EndTurn, None));
    let asked = second.requests();
    assert_eq!(asked.len(), 1);
    wait_result(&asked[0]);
    assert!(rt.waiting().is_none());
    assert_eq!(rt.next_agent_turn(), None);
}

#[tokio::test]
async fn a_wait_whose_time_passed_while_nothing_ran_goes_on_at_once() {
    let fs = Arc::new(MemFs::new());
    let first = waits(json!({"seconds": 0.05, "reason": "a moment"}));
    let mut rt = built(&fs, durable(), &first, Resume::New).await;
    let id = rt.session_id();
    turn_that_waits(&mut rt).await;
    drop(rt);
    tokio::time::sleep(Duration::from_millis(100)).await;

    let second = ScriptedProvider::new([text_answer("on")]);
    let mut rt = built(&fs, durable(), &second, Resume::Id(id)).await;
    assert!(rt.waiting().is_some_and(|w| w.due(haest_core::now_ms())));
    // Armed on start: the overdue alarm rings at once.
    tokio::time::timeout(Duration::from_secs(1), rt.alarm())
        .await
        .expect("an overdue alarm rings at once");
    let input = rt.next_agent_turn().expect("it goes on at once");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    wait_result(&second.requests()[0]);
}

#[tokio::test]
async fn an_event_wakes_its_wait_with_its_payload_kept_across_a_restart() {
    let fs = Arc::new(MemFs::new());
    let first = waits(json!({"event": "deploy", "reason": "the deploy"}));
    let mut rt = built(&fs, durable(), &first, Resume::New).await;
    let id = rt.session_id();
    turn_that_waits(&mut rt).await;

    let other = rt.wake("build", Value::Null).await;
    assert!(
        matches!(&other, Err(WakeError::OtherEvent { waits_for: Some(e), .. }) if e == "deploy"),
        "{other:?}"
    );
    rt.wake("deploy", json!({"build": 7})).await.unwrap();
    assert!(rt.waiting().is_some_and(|w| w.woken));
    // Stopped before the woken turn ran: the event is in the session file.
    drop(rt);

    let second = ScriptedProvider::new([text_answer("deployed")]);
    let mut rt = built(&fs, durable(), &second, Resume::Id(id)).await;
    let input = rt.next_agent_turn().expect("the woken turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let read = wait_result(&second.requests()[0]);
    assert!(
        read.contains("deploy") && read.contains(r#"{"build":7}"#),
        "{read}"
    );
    let gone = rt.wake("deploy", Value::Null).await;
    assert!(matches!(gone, Err(WakeError::NotWaiting)), "{gone:?}");
}

#[tokio::test]
async fn a_message_ends_a_wait_early_and_is_read_next() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({"seconds": 3600, "reason": "an hour"}))]),
        text_answer("ok, not waiting"),
    ]);
    let mut rt = built(&fs, durable(), &model, Resume::New).await;
    turn_that_waits(&mut rt).await;
    let end = rt.human_turn("never mind", &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    let asked = model.requests();
    assert_eq!(asked.len(), 2);
    let sent = format!("{:?}", asked[1].messages);
    let wait = asked[1].messages.iter().find_map(|m| match m {
        Message::Tool(r) if r.tool_name == "Wait" => Some(r),
        _ => None,
    });
    assert!(
        wait.is_some_and(|r| !r.is_error),
        "the wait answered: {sent}"
    );
    assert!(sent.contains("never mind"), "{sent}");
    assert!(rt.waiting().is_none());
}

#[cfg(feature = "session")]
mod driven {
    use haest_session::{Control, Hub, Input, start};

    use super::*;

    #[tokio::test]
    async fn over_a_session_a_wake_goes_on_with_the_payload_and_an_alarm_on_its_own() {
        let fs = Arc::new(MemFs::new());
        let model = ScriptedProvider::new([
            tool_answer(&[("w1", "Wait", json!({"event": "go", "reason": "the go"}))]),
            text_answer("went"),
            tool_answer(&[("w1", "Wait", json!({"seconds": 0.2, "reason": "a moment"}))]),
            text_answer("later"),
        ]);
        let rt = built(&fs, durable(), &model, Resume::New).await;
        let session = start(rt, Hub::new("s"));

        let end = session.turn(Input::human("wait for go")).await.unwrap();
        assert_eq!(end.stop_reason, StopReason::Waiting);
        let wrong = Control::Wake {
            event: "stop".into(),
            payload: Value::Null,
        };
        let refused = session.control(wrong).await.unwrap_err().to_string();
        assert!(refused.contains("wake"), "{refused}");
        let wake = Control::Wake {
            event: "go".into(),
            payload: json!("now"),
        };
        session.control(wake).await.unwrap();
        session.settled().await;
        let asked = model.requests();
        assert_eq!(asked.len(), 2, "the woken turn ran");
        let read = wait_result(&asked[1]);
        assert!(read.contains("go") && read.contains(r#""now""#), "{read}");

        // A wait for a time: the session hears the alarm and goes on alone.
        let end = session.turn(Input::human("wait a moment")).await.unwrap();
        assert_eq!(end.stop_reason, StopReason::Waiting);
        tokio::time::timeout(Duration::from_secs(5), async {
            while model.requests().len() < 4 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the turn went on when its time came");
        wait_result(&model.requests()[3]);
        session.close().await;
    }
}
