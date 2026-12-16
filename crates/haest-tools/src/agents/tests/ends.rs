//! T37: every way a subagent ends reaches its parent EXACTLY ONCE, in time,
//! as the right kind of result, and the hub settles. One row per way of
//! ending, each run in the foreground and in the background, on paused time
//! (the host's clock is tokio's): no API, no process, the matrix in seconds.

mod boundary;
mod members;
mod odd;
mod reopen;

use std::time::Duration;

use haest_core::{Message, testing::task_notifications};
use serde_json::json;
use tokio::time::{Instant, sleep, timeout_at};

use super::support::{ForMain, Rig, Script, answered, call, say};
use crate::agents::AgentDirectory;
use Kind::{Any, Done, Early};
use members::{Main, Member, NAME};

/// How the parent reads the result.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A normal result; a background answer that says it finished.
    Done,
    /// An error result; a background answer that says it was killed or
    /// failed.
    Early,
    /// Not ruled yet (T41: a stop by someone other than the parent): only
    /// that it came, once, in time.
    Any,
}

/// What happens to the member from outside, and when (seconds after the spawn).
#[derive(Clone, Copy)]
enum Poke {
    None,
    /// StopAgent by its parent (a program's, for a foreground member: its
    /// parent's model waits on the call).
    Stop(u64),
    /// Main's turn, the one that started it, is cancelled.
    CancelMain(u64),
}

struct Case {
    name: &'static str,
    member: fn() -> Member,
    poke: Poke,
    /// When the result is due at the latest, in seconds from the spawn:
    /// (foreground, background).
    due: (u64, u64),
    kind: (Kind, Kind),
}

/// What a result may come later than due: a tool that ignores its cancel
/// is given up on a few seconds after the cap, never minutes.
const SLACK: Duration = Duration::from_secs(10);

const fn case(name: &'static str, member: fn() -> Member, due: u64, kind: Kind) -> Case {
    Case {
        name,
        member,
        poke: Poke::None,
        due: (due, due),
        kind: (kind, kind),
    }
}

const CASES: &[Case] = &[
    case("answered", members::answers, 0, Done),
    case("model error", members::model_error, 0, Early),
    case("capped on usd", members::capped_usd, 0, Early),
    case("capped on steps", members::capped_steps, 0, Early),
    case("capped on time", members::capped_time, 250, Early),
    case("wound down", members::wound_down, 0, Early),
    case("a panicking tool", members::panicking_tool, 0, Done),
    case("its loop crashed", members::crashed, 0, Early),
    case("thinking only", members::ends_thinking_only, 0, Done),
    Case {
        poke: Poke::Stop(60),
        // A stop its parent asked for is no error; in the background its
        // answer still says it stopped early.
        kind: (Done, Early),
        ..case("TaskStop by its parent", members::stopped, 60, Done)
    },
    case(
        "TaskStop by a sibling",
        members::stopped_by_a_sibling,
        60,
        Any,
    ),
    Case {
        poke: Poke::CancelMain(60),
        // In the background it runs on and answers in its own time.
        due: (60, 120),
        ..case("cancelled caller", members::caller_cancelled, 60, Done)
    },
    case(
        "silent stream, model_stall",
        members::stall_timeout,
        haest_providers::STALL_TIMEOUT.as_secs(),
        Early,
    ),
    case(
        "silent stream, time cap",
        members::silent_stream,
        300,
        Early,
    ),
    case(
        "a tool that never returns",
        members::tool_never_returns,
        300,
        Early,
    ),
    case("an ask nobody answers", members::ask_unanswered, 600, Done),
    case(
        "an ask past the time cap",
        members::ask_past_the_cap,
        300,
        Early,
    ),
];

#[test]
fn every_way_a_subagent_ends_reaches_its_parent_once_in_time() {
    let mut failed = Vec::new();
    for case in CASES {
        for background in [false, true] {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .start_paused(true)
                .build()
                .unwrap();
            if let Err(why) = rt.block_on(run(case, background)) {
                let mode = if background { "bg" } else { "fg" };
                failed.push(format!("{} ({mode}): {why}", case.name));
            }
        }
    }
    let total = CASES.len() * 2;
    assert!(
        failed.is_empty(),
        "{} of {total} cases failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// One case: the member started by main, its result read once it is due,
/// then an hour more for anything late.
async fn run(case: &Case, background: bool) -> Result<(), String> {
    let m = (case.member)();
    let main = main_script(m.main, background);
    let mut r = Rig::with_host(main, m.script, m.caps, m.host);
    let start = Instant::now();
    let adjust = m.adjust;
    r.adjust(move |d| adjust(d.with_clock(move || clock_ms(start))));
    poke(case.poke, &r);
    let (due, kind) = if background {
        (case.due.1, case.kind.1)
    } else {
        (case.due.0, case.kind.0)
    };
    let by = start + Duration::from_secs(due) + SLACK;
    let turn = timeout_at(by, r.turn("go")).await;
    let arrived = if background {
        arrival(&r, by).await
    } else {
        turn.is_ok().then(Instant::now)
    };
    let Some(at) = arrived else {
        let call = r.tool_results().into_iter().next();
        return Err(format!(
            "no result within {}s (the Agent call: {call:?})",
            due + SLACK.as_secs()
        ));
    };
    // In the background too: main's turn ends, whatever the member does.
    if turn.is_err() {
        return Err(format!("main's turn ran past {}s", due + SLACK.as_secs()));
    }
    let took = (at - start).as_secs_f64();
    let first = result(&r, background).ok_or("no result")?;
    sleep(Duration::from_secs(3600)).await;
    // The Agent call is answered once in both modes (in the background, that
    // it started); the background answer comes once, the foreground none.
    let (results, answers) = (calls_answered(&r), member_answers(&r).len());
    let once = results == 1 && answers == usize::from(background);
    if !once {
        return Err(format!(
            "not exactly one result: {results} call results, {answers} answers"
        ));
    }
    let early = first.0;
    if (kind == Done && early) || (kind == Early && !early) {
        return Err(format!(
            "the wrong kind after {took}s: wanted {kind:?}, got {}",
            first.1
        ));
    }
    if !r.hub.idle() {
        return Err("the hub never settled".into());
    }
    Ok(())
}

/// Main's script: its Agent call (and the sibling's first, with a
/// stopper), then "ok", or a model call that waits to be cancelled.
fn main_script(shape: Main, background: bool) -> Script {
    let member = call(
        "m",
        "Agent",
        json!({"description": NAME, "name": NAME, "prompt": "p", "run_in_background": background}),
    );
    let stopper = call(
        "s",
        "Agent",
        json!({"description": "stopper", "name": "stopper", "prompt": "p", "run_in_background": true}),
    );
    Box::new(move |_, n| {
        let parts = match (n, shape) {
            (0, Main::WithStopper) => vec![stopper.clone(), member.clone()],
            (0, _) => vec![member.clone()],
            (_, Main::Waits) => return Box::pin(std::future::pending()),
            _ => say("ok"),
        };
        Box::pin(async move { parts })
    })
}

/// The host's clock, on tokio's paused time: milliseconds since `start`, from
/// an epoch in the past.
fn clock_ms(start: Instant) -> u64 {
    let since = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
    1_000_000 + since
}

fn poke(poke: Poke, r: &Rig) {
    let (hub, main) = (r.hub.clone(), r.main.control());
    let (at, stop) = match poke {
        Poke::None => return,
        Poke::Stop(at) => (at, true),
        Poke::CancelMain(at) => (at, false),
    };
    tokio::spawn(async move {
        sleep(Duration::from_secs(at)).await;
        if stop {
            hub.stop(NAME);
        } else {
            main.abort();
        }
    });
}

/// When the member's background answer reached main, if it did by `by`.
async fn arrival(r: &Rig, by: Instant) -> Option<Instant> {
    loop {
        if !member_answers(r).is_empty() {
            return Some(Instant::now());
        }
        if Instant::now() >= by {
            return None;
        }
        sleep(Duration::from_millis(100)).await;
    }
}

/// The background answers from the member that reached main.
fn member_answers(r: &Rig) -> Vec<String> {
    let ours = |text: &str| task_notifications(text).iter().any(|n| n.task_id == NAME);
    (r.for_main().into_iter())
        .filter_map(|m| match m {
            ForMain::Answer(text) if ours(&text) => Some(text),
            _ => None,
        })
        .collect()
}

/// How many results main's Agent call for the member got.
fn calls_answered(r: &Rig) -> usize {
    (r.main.history().iter())
        .filter(|m| matches!(m, Message::Tool(t) if t.tool_call_id == "m"))
        .count()
}

/// The member's result: whether it reads as stopped early (in the
/// background: it was killed, or its turn failed), and its text.
fn result(r: &Rig, background: bool) -> Option<(bool, String)> {
    if background {
        let answer = member_answers(r).into_iter().next()?;
        let early = ["killed", "failed"]
            .iter()
            .any(|s| answered(&answer, NAME, s));
        return Some((early, answer));
    }
    r.main.history().iter().find_map(|m| match m {
        Message::Tool(t) if t.tool_call_id == "m" => Some((t.is_error, t.content.clone())),
        _ => None,
    })
}
