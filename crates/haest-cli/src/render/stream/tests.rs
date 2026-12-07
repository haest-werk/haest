use haest::wire::{ApprovalAsk, ApprovalAuto, AskKind, Question};

use super::*;
use crate::{
    mods::too_long,
    render::tests::{status_of, wire_frame},
};

/// An idle status: `queued` wait, `inputs` of them sent for a turn.
fn waits(queued: usize, inputs: usize) -> Outbound {
    let mut status = status_of(State::Idle, "m");
    status.queued = queued;
    status.inputs = inputs;
    Outbound::Status(status)
}

/// An idle status: `n` inputs another program sent wait.
fn idle(n: usize) -> Outbound {
    waits(n, n)
}

#[test]
fn input_from_another_program_queued_while_the_prompt_is_open_is_announced_above_it() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, idle(0)), Instant::now());
        r.prompt_opens(Some(tx.into()));
        r.frame(&wire_frame(2, idle(1)), Instant::now());
        // Already said: the same count again says nothing.
        r.frame(&wire_frame(3, idle(1)), Instant::now());
        r.prompt_closes(None);
        // Not prompting: the turn about to run shows itself.
        r.frame(&wire_frame(4, idle(2)), Instant::now());
    }
    let above: Vec<String> = rx.try_iter().collect();
    assert_eq!(above.len(), 1, "{above:?}");
    assert!(above[0].contains("press Enter"), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

/// An arrival counted under the prompt that holds the session (a job's
/// end, in `queued` alone) adds no line of its own: it is no input sent,
/// and says itself what it is. Input sent after it still does.
#[test]
fn an_arrival_counted_under_the_prompt_is_not_announced_as_input() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, idle(0)), Instant::now());
        r.prompt_opens(Some(tx.into()));
        r.frame(&wire_frame(2, waits(1, 0)), Instant::now());
        let arrival: Vec<String> = rx.try_iter().collect();
        assert!(arrival.is_empty(), "{arrival:?}");
        r.frame(&wire_frame(3, waits(2, 1)), Instant::now());
        r.prompt_closes(None);
    }
    assert_eq!(rx.try_iter().count(), 1, "input sent after it");
    assert!(err.is_empty() && out.is_empty());
}

/// What `r` puts above its open line prompt when another program's input
/// is queued under it.
fn said_of_input_queued_under_the_prompt(
    mut r: Renderer<&mut Vec<u8>, &mut Vec<u8>>,
) -> Vec<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    r.frame(&wire_frame(1, idle(0)), Instant::now());
    r.prompt_opens(Some(tx.into()));
    r.frame(&wire_frame(2, idle(1)), Instant::now());
    r.prompt_closes(None);
    rx.try_iter().collect()
}

/// The line prompt wakes (`wake_on_arrival = auto`, PLAN D93): input
/// another program queues runs by itself, so nothing is said of it.
#[test]
fn input_queued_under_a_line_prompt_that_wakes_waits_for_no_key() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    r.set_wakes(true);
    let above = said_of_input_queued_under_the_prompt(r);
    assert!(above.is_empty(), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

/// A watcher's prompt (`haest attach`) holds nothing: the session runs
/// what it queues as it would with no prompt open, so nothing is said of
/// it.
#[test]
fn input_queued_under_a_watchers_prompt_waits_for_no_key() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let r = Renderer::new(&mut out, &mut err, false, false).watching();
    let above = said_of_input_queued_under_the_prompt(r);
    assert!(above.is_empty(), "{above:?}");
    assert!(err.is_empty() && out.is_empty());
}

/// A running status carrying `texts` as what waits.
fn running_with(texts: &[&str]) -> Outbound {
    let mut status = status_of(State::Running, "m");
    status.waiting = texts.iter().map(|t| (*t).to_owned()).collect();
    status.queued = texts.len();
    Outbound::Status(status)
}

/// At the line prompt, input another program sends while a turn runs is
/// one dim `queued: <text>` line when it first waits (T3): said once
/// while it keeps waiting, silent between turns (the human's own sent
/// line is drawn as sent), and said again if the same text waits again
/// after it landed.
#[test]
fn a_peers_input_arriving_mid_turn_is_announced_once_at_the_line_prompt() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, running_with(&[])), Instant::now());
        r.frame(&wire_frame(2, running_with(&["also this"])), Instant::now());
        r.frame(&wire_frame(3, running_with(&["also this"])), Instant::now());
        r.frame(&wire_frame(4, running_with(&[])), Instant::now());
        r.frame(&wire_frame(5, running_with(&["also this"])), Instant::now());
    }
    let err = String::from_utf8(err).unwrap();
    assert_eq!(err.matches("queued: also this").count(), 2, "{err}");
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
}

/// A multi-line peer text is announced by its first line only. A watcher
/// (`attach`) announces nothing: a text a stop gives back was never shown
/// there.
#[test]
fn a_text_is_announced_by_its_first_line_and_never_to_a_watcher() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(
            &wire_frame(1, running_with(&["peer's\nsecond line"])),
            Instant::now(),
        );
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("queued: peer's …"), "{err}");
    assert!(!err.contains("second line"), "{err}");
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));

    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        r.frame(&wire_frame(1, running_with(&["peer's"])), Instant::now());
    }
    assert!(
        String::from_utf8(err).unwrap().is_empty(),
        "a watcher announces nothing"
    );
    assert!(out.is_empty());
}

/// The draw that asks the open line prompt to give way (`GiveUp::ask`).
const ASKS_TO_GIVE_WAY: &str = "\x1b[A";

fn status(state: State) -> Outbound {
    Outbound::Status(status_of(state, "m"))
}

fn notice(text: &str) -> Outbound {
    let text = text.to_owned();
    Outbound::Notice {
        level: Level::Info,
        text,
    }
}

/// A turn that starts under a line prompt that wakes gives the prompt way
/// as its status is drawn, before any frame after it: everything the turn
/// draws is held until the prompt has given way, then goes where it was,
/// however late the REPL hears of the turn (review N7: the REPL's own
/// subscription raced the renderer, and a short turn was drawn whole above
/// the prompt).
#[test]
fn a_turn_drawn_running_gives_a_waking_prompt_way_before_its_first_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        let runs = r.turn_runs();
        r.frame(&wire_frame(1, status(State::Idle)), Instant::now());
        r.set_wakes(true);
        r.prompt_opens(Some(tx.into()));
        assert!(!*runs.borrow(), "idle");
        r.frame(&wire_frame(2, status(State::Running)), Instant::now());
        assert!(*runs.borrow(), "the turn runs, as drawn");
        r.frame(&wire_frame(3, notice("Woke on its own.")), Instant::now());
        let above: Vec<String> = rx.try_iter().collect();
        assert_eq!(above, [ASKS_TO_GIVE_WAY], "drawn above the prompt");
        r.prompt_gives_way("half typed");
        r.frame(&wire_frame(4, status(State::Idle)), Instant::now());
        assert!(!*runs.borrow(), "the turn ended");
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("Woke on its own."), "{err}");
    assert!(out.is_empty());
}

/// A turn drawn as running before the prompt that wakes opens (it started
/// between the REPL's last look and the prompt's open): the prompt gives
/// way as it opens.
#[test]
fn a_waking_prompt_that_opens_on_a_running_turn_gives_way_at_once() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, status(State::Running)), Instant::now());
        r.set_wakes(true);
        r.prompt_opens(Some(tx.into()));
        r.frame(&wire_frame(2, notice("Woke on its own.")), Instant::now());
    }
    let above: Vec<String> = rx.try_iter().collect();
    assert_eq!(above, [ASKS_TO_GIVE_WAY]);
}

/// Only a prompt that wakes gives way to a turn: not one that holds the
/// session (`wake_on_arrival = off`), nor a watcher's (`haest attach`
/// keeps its prompt open while turns run, the turn drawn above it).
#[test]
fn a_prompt_that_does_not_wake_for_turns_keeps_them_above_it() {
    for watching in [false, true] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let r = Renderer::new(&mut out, &mut err, false, false);
            let mut r = if watching { r.watching() } else { r };
            r.set_wakes(watching);
            r.prompt_opens(Some(tx.into()));
            r.frame(&wire_frame(1, status(State::Running)), Instant::now());
            r.frame(&wire_frame(2, notice("Woke on its own.")), Instant::now());
        }
        let above: Vec<String> = rx.try_iter().collect();
        assert_eq!(above.len(), 1, "watching {watching}: {above:?}");
        assert!(above[0].contains("Woke on its own."), "{above:?}");
    }
}

/// A gap may have dropped the status that ended a turn: no turn is taken
/// to run after one, so a prompt that wakes is not given way for good by a
/// turn long over; and none runs once the stream has ended.
#[test]
fn after_a_gap_or_the_streams_end_no_turn_is_taken_to_run() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut r = Renderer::new(&mut out, &mut err, false, false);
    let runs = r.turn_runs();
    r.frame(&wire_frame(1, status(State::Running)), Instant::now());
    let gap = Outbound::Gap {
        after: 1,
        missed: Some(3),
    };
    r.frame(&wire_frame(5, gap), Instant::now());
    assert!(!*runs.borrow(), "after the gap");
    r.frame(&wire_frame(6, status(State::Compacting)), Instant::now());
    assert!(
        *runs.borrow(),
        "a /compact holds the conversation as a turn does"
    );
    r.ended();
    assert!(!*runs.borrow(), "the stream ended");
}

fn approval_ask(ask: u64) -> Outbound {
    let ask = ApprovalAsk::new(ask, "Bash", "delete the build dir", "rm -rf build");
    Outbound::ApprovalAsk(ask.with_tool_call_id("call-1"))
}

fn answered(ask: u64, answer: Answer, by: Answerer) -> Outbound {
    let answer = Some(answer);
    Outbound::ApprovalAnswered { ask, answer, by }
}

#[test]
fn an_approval_ask_and_its_ending_are_lines_for_a_watcher() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false).watching();
        r.frame(&wire_frame(1, approval_ask(3)), Instant::now());
        // The terminal's own question on the same ask: said already.
        let twin = Question::new("Allow Bash? [y]es / [a]lways / [N]o: ", AskKind::Permission);
        let twin = Outbound::Ask(twin.with_approval(3));
        r.frame(&wire_frame(2, twin), Instant::now());
        r.frame(
            &wire_frame(3, Outbound::ApprovalWithdrawn { ask: 3 }),
            Instant::now(),
        );
        r.frame(&wire_frame(4, approval_ask(4)), Instant::now());
        r.frame(
            &wire_frame(5, answered(4, Answer::Deny, Answerer::Terminal)),
            Instant::now(),
        );
        r.frame(&wire_frame(6, approval_ask(5)), Instant::now());
        r.frame(
            &wire_frame(7, answered(5, Answer::Allow, Answerer::Peer)),
            Instant::now(),
        );
    }
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.contains("Approval asked for Bash: delete the build dir"),
        "{err}"
    );
    assert!(!err.contains("[y]es"), "the question twice: {err}");
    assert!(err.contains("withdrawn"), "{err}");
    assert!(
        err.contains("ask 4 answered at its terminal: deny"),
        "{err}"
    );
    assert!(
        err.contains("ask 5 answered by another program: allow"),
        "{err}"
    );
}

/// What a watcher draws of `frames`, on stderr.
fn watched(frames: Vec<Outbound>) -> String {
    watched_on(frames, || 80)
}

/// What a watcher draws of `frames`, on stderr, a terminal `columns()`
/// wide.
fn watched_on(frames: Vec<Outbound>, columns: fn() -> usize) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false)
            .err_columns(columns)
            .watching();
        for (seq, frame) in (1..).zip(frames) {
            r.frame(&wire_frame(seq, frame), Instant::now());
        }
    }
    String::from_utf8(err).unwrap()
}

/// Characters a terminal draws as blank cells or as nothing, though they
/// are not whitespace: a Hangul filler and the blank braille pattern.
const BLANK: [char; 2] = ['\u{3164}', '\u{2800}'];

/// `drawn` shows each of [`BLANK`] as its escape, never as it is.
fn shows_blank_as_escapes(drawn: &str) {
    for c in BLANK {
        let escape = c.escape_unicode().to_string();
        assert!(!drawn.contains(c), "{escape} raw in {drawn:?}");
        assert!(drawn.contains(&escape), "{drawn}");
    }
}

/// A watcher's line for an approval ask hides nothing of it, as the
/// conversation's own terminal does not: a character that draws blank
/// shows as its escape, in the tool's name (a mod file's path, for a
/// reload) and in the description.
#[test]
fn a_watchers_approval_ask_shows_what_draws_blank_as_its_escape() {
    let pad: String = BLANK.iter().collect::<String>().repeat(40);
    let ask = Outbound::ApprovalAsk(ApprovalAsk::new(
        1,
        format!("/work/.haest/mods/tidy.js{pad}"),
        format!("load the changed mod file{pad}, which runs with your trust"),
        String::new(),
    ));
    let drawn = watched(vec![ask]);
    shows_blank_as_escapes(&drawn);
    assert!(drawn.contains("load the changed mod file"), "{drawn}");
    assert!(drawn.contains("trust"), "{drawn}");
}

/// A watcher's line for an approval ask counts the blank lines in its
/// tool's name and its description, as the conversation's own terminal
/// does: `rm -rf ~`, 299 blank lines and `ls` take 3 lines, not 301.
#[test]
fn a_watchers_approval_ask_counts_its_blank_lines() {
    let lined = format!("rm -rf ~{}ls", "\n".repeat(300));
    for (tool, description) in [("Bash", lined.as_str()), (lined.as_str(), "delete")] {
        let ask = ApprovalAsk::new(1, tool, description, String::new());
        too_long::counts_the_blank_lines(&watched(vec![Outbound::ApprovalAsk(ask)]));
    }
}

/// A watcher's line for an approval ask fits the screen with a description
/// too long for it ([`too_long::descriptions`]), as the conversation's own
/// terminal does: what it says of the ask starts and ends on it.
#[test]
fn a_watchers_approval_ask_too_long_for_the_screen_fits_it() {
    for (description, start, end) in too_long::descriptions() {
        let ask = ApprovalAsk::new(1, "Bash", description, String::new());
        let drawn = watched(vec![Outbound::ApprovalAsk(ask)]);
        assert!(
            too_long::fits(&drawn),
            "{} rows: {drawn}",
            too_long::rows(&drawn, 100)
        );
        assert!(drawn.contains(start), "{drawn}");
        assert!(drawn.contains(end), "{drawn}");
    }
}

/// A watcher's line for an approval ask shows the command it holds beside
/// its description, as the conversation's own terminal does, cut to fit
/// as the question cuts it ([`too_long::commands`]).
#[test]
fn a_watchers_approval_ask_shows_its_command() {
    for (command, start, end) in too_long::commands() {
        let ask = ApprovalAsk::new(1, "Bash", too_long::TIDY, command);
        too_long::shows_command(&watched(vec![Outbound::ApprovalAsk(ask)]), start, end);
    }
}

/// The line for a call an earlier ALWAYS let through shows the command it
/// runs beside its description, as its ask did, cut to fit as the question
/// cuts it ([`too_long::commands`]).
#[test]
fn a_call_allowed_always_shows_its_command() {
    for (command, start, end) in too_long::commands() {
        let auto = ApprovalAuto::new("Bash", too_long::TIDY).with_preview(command);
        too_long::shows_command(&watched(vec![Outbound::ApprovalAuto(auto)]), start, end);
    }
}

/// A watcher's line for an approval ask, and the line for a call an earlier
/// ALWAYS let through, never let the command under them fake a question:
/// one that would wrap is drawn in numbered rows haest wraps itself. On a
/// terminal of each of [`too_long::WIDTHS`], the two lines of
/// [`too_long::faking`] for that width start no row there as a question
/// or its answer does.
#[test]
fn no_line_a_watcher_draws_lets_a_command_fake_a_question() {
    for (cols, columns) in too_long::WIDTHS.into_iter().zip(COLUMNS) {
        for command in too_long::faking_lines(cols) {
            fakes_nothing_watched("Bash", too_long::TIDY, &command, columns);
        }
    }
}

/// Nor its tool's name, which the model picks for a mod's reload ask, or
/// its description: with each of [`too_long::faking_names`] as the name,
/// or each of [`too_long::faking_descriptions`] as the description, no
/// line a watcher draws starts a row as a question or its answer does, on
/// a terminal of each of [`too_long::WIDTHS`].
#[test]
fn no_line_a_watcher_draws_lets_a_tool_name_or_description_fake_a_question() {
    for columns in COLUMNS {
        for name in too_long::faking_names() {
            fakes_nothing_watched(&name, too_long::TIDY, "", columns);
        }
        for description in too_long::faking_descriptions() {
            fakes_nothing_watched("Bash", &description, "", columns);
        }
    }
}

/// Nor a tool's name or a description that ends on the last column of its
/// row, which the `:` or the space of haest's after it would push to
/// start the next row in the TUI's pane: with each of
/// [`too_long::filling`] as the name, with a description and with none,
/// or as the description, no line a watcher draws starts a row as a
/// question or its answer does, on a terminal of each of
/// [`too_long::WIDTHS`].
#[test]
fn no_line_a_watcher_draws_lets_a_part_that_fills_its_row_fake_a_question() {
    for columns in COLUMNS {
        for text in too_long::filling() {
            fakes_nothing_watched(&text, too_long::TIDY, "", columns);
            fakes_nothing_watched(&text, "", "", columns);
            fakes_nothing_watched("Bash", &text, "", columns);
        }
    }
}

/// On a terminal narrower than haest's own words in them, a watcher's line
/// for an approval ask (`Approval asked for what is below (ask 1)`) and the
/// line for a call an earlier ALWAYS let through (`Allowed Bash (always)`)
/// break those words at a space, in the rows the TUI's pane draws them in,
/// never inside a word (F28).
#[test]
fn a_line_a_terminal_lays_out_about_an_ask_breaks_at_a_space() {
    let asked = ApprovalAsk::new(1, "Bash", too_long::TIDY, String::new());
    let auto = ApprovalAuto::new("Bash", too_long::TIDY);
    for frame in [Outbound::ApprovalAsk(asked), Outbound::ApprovalAuto(auto)] {
        too_long::rows_as_the_pane_draws(&watched_on(vec![frame], || 20), 20);
    }
}

/// [`too_long::WIDTHS`], each as a renderer asks its terminal's width.
const COLUMNS: [fn() -> usize; 5] = [|| 40, || 60, || 70, || 79, || 80];

/// The sweeps above check the widths they name: [`COLUMNS`] are
/// [`too_long::WIDTHS`].
#[test]
fn the_columns_checked_are_the_widths() {
    assert_eq!(COLUMNS.map(|columns| columns()), too_long::WIDTHS);
}

/// No line a watcher draws of an ask with `tool`, `description` and
/// `preview` (the ask's, and the one for a call an ALWAYS let through)
/// starts a row as a question or its answer does on its terminal,
/// `columns()` wide.
fn fakes_nothing_watched(tool: &str, description: &str, preview: &str, columns: fn() -> usize) {
    let cols = columns();
    let asked = ApprovalAsk::new(1, tool, description, preview);
    let auto = ApprovalAuto::new(tool, description).with_preview(preview);
    let frames = [Outbound::ApprovalAsk(asked), Outbound::ApprovalAuto(auto)];
    let drawn = frames.map(|frame| watched_on(vec![frame], columns));
    let faked = drawn
        .each_ref()
        .map(|d| too_long::asked_and_answered_on(d, cols));
    assert_eq!(faked, [(0, 0); 2], "{cols} wide:\n{}", drawn.join("\n\n"));
}

/// The line for a call an earlier ALWAYS let through hides nothing of it
/// either, at a watcher as at the conversation's own terminal.
#[test]
fn a_call_allowed_always_shows_what_draws_blank_as_its_escape() {
    let pad: String = BLANK.iter().collect::<String>().repeat(40);
    let auto = Outbound::ApprovalAuto(ApprovalAuto::new(
        format!("Bash{pad}"),
        format!("delete the build dir{pad}; and the home dir"),
    ));
    shows_blank_as_escapes(&watched(vec![auto]));
}

/// The line for a call an earlier ALWAYS let through fits the screen with
/// a description too long for it ([`too_long::descriptions`]), as an
/// ask's lines do: what it says of the call starts and ends on it.
#[test]
fn a_call_allowed_always_too_long_for_the_screen_fits_it() {
    for (description, start, end) in too_long::descriptions() {
        let auto = Outbound::ApprovalAuto(ApprovalAuto::new("Bash", description));
        let drawn = watched(vec![auto]);
        assert!(
            too_long::fits(&drawn),
            "{} rows: {drawn}",
            too_long::rows(&drawn, 100)
        );
        assert!(drawn.contains(start), "{drawn}");
        assert!(drawn.contains(end), "{drawn}");
    }
}

/// At the conversation's own terminal an approval ask is the terminal's
/// own question: its frames add no line, except a peer's answer, which
/// says why the question ended.
#[test]
fn at_its_own_terminal_only_a_peers_answer_is_a_line() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, approval_ask(3)), Instant::now());
        r.frame(
            &wire_frame(2, Outbound::ApprovalWithdrawn { ask: 3 }),
            Instant::now(),
        );
        r.frame(&wire_frame(3, approval_ask(4)), Instant::now());
        r.frame(
            &wire_frame(4, answered(4, Answer::Deny, Answerer::Terminal)),
            Instant::now(),
        );
    }
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
    {
        let mut r = Renderer::new(&mut out, &mut err, false, false);
        r.frame(&wire_frame(1, approval_ask(5)), Instant::now());
        r.frame(
            &wire_frame(2, answered(5, Answer::Deny, Answerer::Peer)),
            Instant::now(),
        );
    }
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("Another program denied it."), "{err}");
    assert!(out.is_empty());
}

/// An answer a newer haest adds (`allow_session`) is no word this haest
/// knows: never said as a denial, by a watcher or at the terminal a peer
/// answered for, as the call may well run.
#[test]
fn an_answer_this_haest_does_not_know_is_never_said_as_a_denial() {
    let said = |answer: &str, watching: bool| {
        let line = serde_json::json!(
            {"type": "approval_answered", "ask": 4, "answer": answer, "by": "peer"}
        );
        let body: Outbound = serde_json::from_value(line).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        {
            let r = Renderer::new(&mut out, &mut err, false, false);
            let mut r = if watching { r.watching() } else { r };
            r.frame(&wire_frame(1, body), Instant::now());
        }
        String::from_utf8(err).unwrap()
    };
    for watching in [false, true] {
        let unknown = said("allow_session", watching);
        assert!(!unknown.is_empty(), "watching: {watching}");
        assert_ne!(unknown, said("deny", watching), "watching: {watching}");
    }
}
