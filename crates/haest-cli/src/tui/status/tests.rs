mod compact;
mod estimated;
mod sandbox;
mod stop;

use std::time::Instant;

use haest::{
    AssistantMessage, AssistantPart, StopReason, ToolCall,
    wire::{Envelope, JobInfo, State, SubagentStarted},
};
use ratatui_core::text::Line;
use serde_json::json;
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::{
    place::{Place, checkout},
    render::tests::{loop_frame, status_of, wire_frame},
};

/// The row as the renderer feeds it: each frame, then what runs as the
/// renderer's own `TurnStatus` has it after the frame.
#[derive(Default)]
struct Fed {
    row: StatusRow,
    turn: TurnStatus,
}

impl Fed {
    fn on(&mut self, frame: &Frame, now: Instant) -> bool {
        self.turn.on_frame(frame, now);
        self.row.on(frame, &self.turn)
    }
}

fn text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

/// The spends a row shows, in order: the turn's, then the session's.
fn dollars(row: &str) -> Vec<&str> {
    row.split_whitespace().filter(|w| w.contains('$')).collect()
}

/// The numbers a row shows, in order.
fn counts(row: &str) -> Vec<u64> {
    row.split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn bash(command: &str) -> ToolCall {
    ToolCall {
        id: "c1".into(),
        name: "Bash".into(),
        input: json!({ "command": command }).as_object().cloned().unwrap(),
    }
}

/// The model's name has no digit, so the counts a row shows are the row's.
const MODEL: &str = "acme:big-model";

fn status(queued: usize) -> Outbound {
    let mut status = status_of(State::Running, MODEL);
    status.queued = queued;
    Outbound::Status(status)
}

/// A status that says the conversation has spent `usd`, `estimated` or not.
fn spent(state: State, usd: f64, estimated: bool) -> Outbound {
    let mut status = status_of(state, MODEL);
    status.usd = Some(usd);
    status.usd_estimated = estimated;
    Outbound::Status(status)
}

fn subagent(seq: u64, id: &str, body: Outbound) -> Frame {
    Envelope {
        path: Path::subagent(id),
        ..wire_frame(seq, body)
    }
}

/// The activity row says what the running turn does as its frames come
/// (the tool that runs); the rows under the composer, what it has spent so
/// far and once it ended, the whole turn's; the model it talks to stays.
#[test]
fn the_rows_follow_the_turn_from_its_tool_call_to_its_spend() {
    let now = Instant::now();
    let mut fed = Fed::default();
    assert!(fed.on(&wire_frame(1, status(0)), now));
    assert!(text(&fed.row.footer(200)[0]).contains(MODEL));

    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    assert!(fed.on(&loop_frame(2, start), now));
    assert!(fed.row.ticking(), "a turn runs: its clock moves");
    let mut message = AssistantMessage::start("p", "m");
    message
        .content
        .push(AssistantPart::ToolCall(bash("cargo test")));
    message.usage.input = 1200;
    message.usage.output = 34;
    assert!(fed.on(&loop_frame(3, LoopEvent::Assistant { message }), now));
    let running = text(&fed.row.activity(now, 200));
    assert!(running.contains("cargo test"), "{running}");
    let spent = text(&fed.row.footer(200)[1]);
    assert!(spent.contains("1.2k in / 34 out"), "spent so far: {spent}");

    let usage = Usage::default().with_input(5000).with_output(60);
    let end = LoopEvent::turn_end(haest::TurnOutcome::new(StopReason::EndTurn), usage, 1);
    assert!(fed.on(&loop_frame(4, end), now));
    assert!(!fed.row.ticking());
    assert_eq!(text(&fed.row.activity(now, 200)), "", "nothing runs");
    let [place, spent] = fed.row.footer(200).map(|l| text(&l));
    assert!(spent.contains("5.0k in / 60 out"), "{spent}");
    assert!(place.contains(MODEL), "{place}");
}

/// Under the composer, as pi has them: where haest works and on which
/// branch, then the model and its effort at the right; under that what the
/// turn spent and how full the context is, then the key for a new line at
/// the right.
#[test]
fn under_the_composer_the_rows_say_where_which_model_what_it_spent() {
    let now = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let work = checkout(home.path(), "p/work", "main");
    let mut fed = Fed {
        row: StatusRow::at(Place::of(work, home.path())),
        ..Fed::default()
    };
    let mut snapshot = status_of(State::Idle, MODEL);
    snapshot.effort = Some("low".into());
    snapshot.usd = Some(0.0456);
    snapshot.context = Some(24_000);
    snapshot.window = Some(200_000);
    fed.on(&wire_frame(1, Outbound::Status(snapshot)), now);
    let usage = Usage::default().with_input(11_300).with_output(654);
    let end = LoopEvent::turn_end(haest::TurnOutcome::new(StopReason::EndTurn), usage, 1);
    fed.on(&loop_frame(2, end), now);
    let [place, spent] = fed.row.footer(80).map(|l| text(&l));
    assert!(place.starts_with("~/p/work (main)"), "{place}");
    assert!(place.ends_with("acme:big-model · low effort"), "{place}");
    assert!(spent.starts_with("11.3k in / 654 out"), "{spent}");
    assert_eq!(dollars(&spent), ["$0.0456"], "the session's: {spent}");
    assert!(spent.contains("12% of 200.0k"), "{spent}");
    assert!(spent.ends_with("Ctrl+J new line"), "{spent}");
    assert_eq!(place.width(), 80);
    assert_eq!(spent.width(), 80);
}

/// A narrow terminal gets rows that fit it: the right side goes first, and
/// a place too long keeps its end (the directory and its branch).
#[test]
fn narrow_rows_fit_and_keep_what_matters() {
    let now = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let long = "projects/somewhere/very/deep/inside/a/tree/work";
    let work = checkout(home.path(), long, "main");
    let mut fed = Fed {
        row: StatusRow::at(Place::of(work, home.path())),
        ..Fed::default()
    };
    fed.on(&wire_frame(1, status(4)), now);
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    for width in [20, 30, 60] {
        let shown = text(&fed.row.activity(now, width));
        assert!(shown.width() <= usize::from(width), "{width}: {shown}");
        assert!(shown.contains("Bash"), "{width}: {shown}");
        let [place, spent] = fed.row.footer(width).map(|l| text(&l));
        assert!(place.width() <= usize::from(width), "{width}: {place}");
        assert!(spent.width() <= usize::from(width), "{width}: {spent}");
        assert!(place.ends_with("work (main)"), "{width}: {place}");
    }
    let queued: Vec<String> = fed
        .row
        .queued(std::iter::empty(), 20)
        .iter()
        .map(text)
        .collect();
    assert!(counts(&queued.concat()).contains(&4), "{queued:?}");
}

/// What waits (the stream's queue and the lines typed meanwhile), the jobs
/// and the subagents running are counted on the activity row, and each
/// goes when it is over.
#[test]
fn the_activity_row_counts_what_waits_and_what_runs_beside_the_turn() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, status(2)), now);
    let jobs = Outbound::Jobs {
        running: vec![JobInfo::new("b1", "sleep 9", "wait")],
    };
    assert!(fed.on(&wire_frame(2, jobs), now));
    let started = |seq, id: &str| {
        subagent(
            seq,
            id,
            Outbound::SubagentStarted(SubagentStarted::new(id, "main", "look")),
        )
    };
    assert!(fed.on(&started(3, "a1"), now));
    assert!(fed.on(&started(4, "a2"), now));
    // 1 job, 2 subagents: what waits has its own rows.
    assert_eq!(counts(&text(&fed.row.activity(now, 200))), [1, 2]);

    let stopped = subagent(5, "a1", Outbound::SubagentStopped { ok: true });
    assert!(fed.on(&stopped, now));
    assert!(fed.on(&wire_frame(6, Outbound::Jobs { running: vec![] }), now));
    assert!(fed.on(&wire_frame(7, status(0)), now));
    assert_eq!(counts(&text(&fed.row.activity(now, 200))), [1]);
    // The same again changes nothing.
    assert!(!fed.on(&wire_frame(8, status(0)), now));
}

/// While no turn runs, the rows name the key for a new line in the
/// composer that works at every terminal, tmux with no extended keys too
/// (Shift+Enter is Enter there); while one runs, they do not.
#[test]
fn between_turns_the_rows_name_the_key_for_a_new_line() {
    let now = Instant::now();
    let mut fed = Fed::default();
    fed.on(&wire_frame(1, status(0)), now);
    assert!(text(&fed.row.footer(80)[1]).contains("Ctrl+J new line"));
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    assert!(!text(&fed.row.footer(80)[1]).contains("Ctrl+J"));
}

/// The conversation's spend never lags the turn's: while a turn runs it is
/// what the conversation had spent before it plus what the turn has spent
/// so far (a status that comes in between is not counted twice), and from
/// the turn's end it is the whole of it.
#[test]
fn the_sessions_spend_includes_the_running_turns() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let snapshot = |state, usd| spent(state, usd, false);
    fed.on(&wire_frame(1, snapshot(State::Idle, 0.01)), now);
    let start = LoopEvent::ToolCallStart {
        id: "c1".into(),
        name: "Bash".into(),
    };
    fed.on(&loop_frame(2, start), now);
    let mut message = AssistantMessage::start("p", "m");
    message.usage.input = 1200;
    message.usage.cost_usd = Some(0.0005);
    fed.on(&loop_frame(3, LoopEvent::Assistant { message }), now);
    // The turn's spend, then the session's.
    let shown = |fed: &Fed| dollars(&text(&fed.row.footer(200)[1])).join(" ");
    assert_eq!(shown(&fed), "$0.0005 $0.0105");

    fed.on(&wire_frame(4, snapshot(State::Running, 0.0105)), now);
    assert_eq!(shown(&fed), "$0.0005 $0.0105", "counted once");

    let usage = Usage::default().with_input(1200).with_cost_usd(0.0005);
    let end = LoopEvent::turn_end(haest::TurnOutcome::new(StopReason::EndTurn), usage, 1);
    fed.on(&loop_frame(5, end), now);
    assert_eq!(shown(&fed), "$0.0005 $0.0105", "at the end");
}

/// What the conversation queued is listed by its text, one row each,
/// control characters inert, past a few counted in one more row, never
/// wider than the pane; the human's typed lines come after it.
#[test]
fn queued_inputs_are_listed_by_their_text_then_counted() {
    let now = Instant::now();
    let mut fed = Fed::default();
    let mut status = status_of(State::Running, "m");
    status.queued = 7;
    status.waiting = vec![
        "first \u{1b}[31mred".into(),
        "x".repeat(300),
        "third".into(),
        "fourth".into(),
        "fifth".into(),
    ];
    assert!(fed.on(&wire_frame(1, Outbound::Status(status)), now));
    let rows: Vec<String> = fed
        .row
        .queued(["typed"].into_iter(), 30)
        .iter()
        .map(text)
        .collect();
    assert!(rows.len() < 7, "a few listed, the rest counted: {rows:?}");
    assert!(
        rows[0].contains("first") && !rows[0].contains('\u{1b}'),
        "{rows:?}"
    );
    assert!(rows.iter().all(|r| r.width() <= 30), "{rows:?}");
    assert!(counts(rows.last().unwrap()).contains(&5), "{rows:?}");
    assert!(
        !rows.iter().any(|r| r.contains("typed")),
        "listed in order: {rows:?}"
    );

    let mut few = status_of(State::Running, "m");
    few.queued = 1;
    few.waiting = vec!["one".into()];
    fed.on(&wire_frame(2, Outbound::Status(few)), now);
    let rows: Vec<String> = fed
        .row
        .queued(["typed"].into_iter(), 30)
        .iter()
        .map(text)
        .collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(
        rows[0].contains("one") && rows[1].contains("typed"),
        "{rows:?}"
    );
    assert!(fed.row.queued(std::iter::empty(), 30).len() == 1);
}
