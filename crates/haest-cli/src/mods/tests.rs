use std::time::Duration;

use haest::{
    session::{Body, Hub, Subscription},
    wire::Outbound,
};

use super::*;
use crate::mods::too_long;
use crate::render::{AFTER_THE_QUESTION, AT_ENTER, ONCE_FREE, Renderer};

#[test]
fn only_yes_or_always_allow_and_silence_is_no() {
    assert_eq!(answer(Some("y\n")), ApprovalAnswer::Allow);
    assert_eq!(answer(Some(" YES ")), ApprovalAnswer::Allow);
    assert_eq!(answer(Some("a\n")), ApprovalAnswer::AllowAlways);
    assert_eq!(answer(Some("\n")), ApprovalAnswer::Deny);
    assert_eq!(answer(Some("sure")), ApprovalAnswer::Deny);
    assert_eq!(answer(None), ApprovalAnswer::Deny);
}

/// Characters a terminal draws as blank cells or as nothing, though
/// they are not whitespace: a Hangul filler and the blank braille
/// pattern.
const BLANK: [char; 2] = ['\u{3164}', '\u{2800}'];

/// An ask whose tool name and description each hide a run of
/// [`BLANK`].
fn padded() -> ApprovalRequest {
    let pad = BLANK.iter().collect::<String>().repeat(40);
    ApprovalRequest::new(
        format!("Bash{pad}"),
        format!("delete the build dir{pad}; and the home dir"),
    )
}

/// The terminal's prompter, `interactive` as given, over a stream of
/// its own that the returned subscription follows. Nothing draws the
/// stream: its lines are read off it.
fn terminal(interactive: Result<(), NoTerminal>) -> (Arc<TermUi>, TermPrompter, Subscription) {
    let hub = Hub::new("s");
    let stream = hub.subscribe(0);
    let term = Renderer::new(std::io::stdout(), std::io::stderr(), false, false);
    let ui = Arc::new(TermUi::with_hub(term, hub));
    (ui.clone(), TermPrompter::new(ui, interactive), stream)
}

/// The text of the next notice on `stream`.
async fn notice(stream: &mut Subscription) -> String {
    loop {
        let frame = tokio::time::timeout(Duration::from_secs(5), stream.recv())
            .await
            .expect("the stream waited 5 s")
            .expect("the stream closed");
        if let Body::Wire(Outbound::Notice { text, .. }) = &frame.body {
            return text.clone();
        }
    }
}

/// `line` shows each of [`BLANK`] as its escape, never as it is.
fn shows_blank_as_escapes(line: &str) {
    for c in BLANK {
        let escape = c.escape_unicode().to_string();
        assert!(!line.contains(c), "{escape} raw in {line:?}");
        assert!(line.contains(&escape), "{line}");
    }
}

/// An ask nobody can answer here is denied with a line that hides
/// nothing of what it denied.
#[tokio::test]
async fn a_refused_ask_shows_what_draws_blank_as_its_escape() {
    let (_ui, terminal, mut stream) = terminal(Err(NoTerminal::Stdin));
    assert_eq!(terminal.prompt(&padded()).await, ApprovalAnswer::Deny);
    shows_blank_as_escapes(&notice(&mut stream).await);
}

/// An ask that waits for the terminal's reader says so in a line that
/// hides nothing of what waits.
#[tokio::test]
async fn an_ask_that_waits_shows_what_draws_blank_as_its_escape() {
    let (ui, terminal, mut stream) = terminal(Ok(()));
    let _reading = ui.reader.stdin().lock().await;
    let asking = tokio::spawn(async move { terminal.prompt(&padded()).await });
    shows_blank_as_escapes(&notice(&mut stream).await);
    asking.abort();
}

/// An ask whose description is `rm -rf ~`, 299 blank lines and `ls`,
/// as a mod's may be.
fn lined() -> ApprovalRequest {
    ApprovalRequest::new("Bash", format!("rm -rf ~{}ls", "\n".repeat(300)))
}

/// The line that denies an ask nobody can answer, and the one that says
/// an ask waits, count its description's blank lines.
#[tokio::test]
async fn a_refused_or_waiting_ask_counts_its_blank_lines() {
    let (_ui, refusing, mut stream) = terminal(Err(NoTerminal::Stdin));
    assert_eq!(refusing.prompt(&lined()).await, ApprovalAnswer::Deny);
    too_long::counts_the_blank_lines(&notice(&mut stream).await);

    let (ui, waiting, mut stream) = terminal(Ok(()));
    let _reading = ui.reader.stdin().lock().await;
    let asking = tokio::spawn(async move { waiting.prompt(&lined()).await });
    too_long::counts_the_blank_lines(&notice(&mut stream).await);
    asking.abort();
}

/// The line that denies an ask nobody can answer, and the one that says
/// an ask waits, fit the screen with a description too long for it
/// ([`too_long::descriptions`]): what they say of the ask starts and
/// ends on it.
#[tokio::test]
async fn a_refused_or_waiting_ask_too_long_for_the_screen_fits_it() {
    let fits = |line: &str, start: &str, end: &str| {
        assert!(
            too_long::fits(line),
            "{} rows: {line}",
            too_long::rows(line, 100)
        );
        assert!(line.contains(start), "{line}");
        assert!(line.contains(end), "{line}");
    };
    for (description, start, end) in too_long::descriptions() {
        let req = ApprovalRequest::new("Bash", description);
        let (_ui, refusing, mut stream) = terminal(Err(NoTerminal::Stdin));
        assert_eq!(refusing.prompt(&req).await, ApprovalAnswer::Deny);
        fits(&notice(&mut stream).await, start, end);

        let (ui, waiting, mut stream) = terminal(Ok(()));
        let _reading = ui.reader.stdin().lock().await;
        let asking = tokio::spawn(async move { waiting.prompt(&req).await });
        fits(&notice(&mut stream).await, start, end);
        asking.abort();
    }
}

/// The line for a call an earlier ALWAYS let through fits the screen
/// with a description too long for it, as an ask's lines do.
#[tokio::test]
async fn a_call_allowed_always_too_long_for_the_screen_fits_it() {
    for (description, start, end) in too_long::descriptions() {
        let (_ui, terminal, mut stream) = terminal(Ok(()));
        terminal.auto_approved(&ApprovalRequest::new("Bash", description));
        let line = notice(&mut stream).await;
        let rows = too_long::rows(&line, 100);
        assert!(too_long::fits(&line), "{rows} rows: {line}");
        assert!(line.contains(start), "{line}");
        assert!(line.contains(end), "{line}");
    }
}

/// Every line about an ask (the one that denies it, the one that says
/// it waits, the one for a call an ALWAYS let through) shows the
/// command it holds beside its description, as the question does, cut
/// to fit as the question cuts it ([`too_long::commands`]).
#[tokio::test]
async fn an_asks_lines_show_its_command() {
    for (command, start, end) in too_long::commands() {
        let req = ApprovalRequest::new("Bash", too_long::TIDY).with_input_preview(command);
        let (_ui, refusing, mut stream) = terminal(Err(NoTerminal::Stdin));
        assert_eq!(refusing.prompt(&req).await, ApprovalAnswer::Deny);
        too_long::shows_command(&notice(&mut stream).await, start, end);

        let (_ui, allowing, mut stream) = terminal(Ok(()));
        allowing.auto_approved(&req);
        too_long::shows_command(&notice(&mut stream).await, start, end);

        let (ui, waiting, mut stream) = terminal(Ok(()));
        let _reading = ui.reader.stdin().lock().await;
        let asking = tokio::spawn(async move { waiting.prompt(&req).await });
        too_long::shows_command(&notice(&mut stream).await, start, end);
        asking.abort();
    }
}

/// No line about an ask lets the command under it fake a question: a
/// command that would wrap is drawn in numbered rows haest wraps
/// itself, so none of it starts a row. Under the line that denies an
/// ask, the one that says it waits and the one for a call an ALWAYS let
/// through, each drawn for a terminal of each of [`too_long::WIDTHS`],
/// the two lines of each of [`too_long::faking`] for that width start
/// no row there as a question or its answer does.
#[test]
fn no_line_about_an_ask_lets_its_command_fake_a_question() {
    for cols in too_long::WIDTHS {
        for command in too_long::faking_lines(cols) {
            let req = ApprovalRequest::new("Bash", too_long::TIDY).with_input_preview(command);
            fakes_nothing(&req, cols);
        }
    }
}

/// Nor its tool's name, which the model picks for a mod's reload ask
/// (the mod file's path), or its description: haest's own words start
/// each line, and a name or a description that would wrap there, or
/// holds a line end, or is cut, goes on lines of its own under the
/// line, under a heading of haest's, in rows haest wraps itself. With
/// each of [`too_long::faking_names`] as the name, or each of
/// [`too_long::faking_descriptions`] as the description, no line
/// about the ask starts a row as a question or its answer does, on a
/// terminal of each of [`too_long::WIDTHS`] it is drawn for.
#[test]
fn no_line_about_an_ask_lets_its_tool_name_or_description_fake_a_question() {
    for cols in too_long::WIDTHS {
        for name in too_long::faking_names() {
            fakes_nothing(&ApprovalRequest::new(name, too_long::TIDY), cols);
        }
        for description in too_long::faking_descriptions() {
            fakes_nothing(&ApprovalRequest::new("Bash", description), cols);
        }
    }
}

/// Nor a tool's name or a description that ends on the last column of
/// its row: the `:` or the space of haest's after it would push its
/// last word to start the next row in the TUI's pane. With each of
/// [`too_long::filling`] as the name, with a description and with
/// none, or as the description, no line about the ask starts a row as
/// a question or its answer does, on a terminal of each of
/// [`too_long::WIDTHS`].
#[test]
fn no_line_about_an_ask_lets_a_part_that_fills_its_row_fake_a_question() {
    for cols in too_long::WIDTHS {
        for text in too_long::filling() {
            fakes_nothing(&ApprovalRequest::new(&text, too_long::TIDY), cols);
            fakes_nothing(&ApprovalRequest::new(&text, ""), cols);
            fakes_nothing(&ApprovalRequest::new("Bash", text), cols);
        }
    }
}

/// When an ask that waits is asked, as the terminal's renderer says it
/// (`Renderer::ask_waits`): at an open prompt's Enter, after the
/// question on the screen, or once the terminal is free.
const WHENS: [&str; 3] = [AT_ENTER, AFTER_THE_QUESTION, ONCE_FREE];

/// The lines about `req` at a terminal `cols` wide, as the prompter
/// draws them for it: the one that denies it, the one for a call an
/// ALWAYS let through, and the one that says it waits, for each of
/// [`WHENS`].
fn lines_about(req: &ApprovalRequest, cols: usize) -> [String; 5] {
    let [enter, after, free] = WHENS.map(|when| waiting(req, when, cols));
    [
        denied(req, NoTerminal::Stdin, cols),
        allowed(req, cols),
        enter,
        after,
        free,
    ]
}

/// No line about `req` ([`lines_about`]) drawn for a terminal `cols`
/// wide starts a row there as a question or its answer does.
fn fakes_nothing(req: &ApprovalRequest, cols: usize) {
    let lines = lines_about(req, cols);
    let faked = lines
        .each_ref()
        .map(|l| too_long::asked_and_answered_on(l, cols));
    assert_eq!(faked, [(0, 0); 5], "{cols} wide:\n{}", lines.join("\n\n"));
}
