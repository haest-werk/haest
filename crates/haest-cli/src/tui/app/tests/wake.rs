//! A turn that starts by itself while the composer is open
//! (`wake_on_arrival`): the prompt withdraws its read, and from then on the
//! pane is as it is during any turn.

use super::*;

/// The prompt withdraws the read `line` waited on.
fn withdraw(app: &mut App<TestBackend>, line: oneshot::Receiver<Typed>) {
    app.request(Request::WithdrawRead(line)).unwrap();
    app.draw(Instant::now()).unwrap();
}

/// The half-typed text stays in the composer while the arrival's turn
/// draws above the pane. Ctrl+C then stops the turn and leaves the text;
/// Enter queues the line for after the turn, as during any turn.
#[test]
fn a_turn_under_the_open_composer_keeps_what_was_typed() {
    let mut app = app(40, 12);
    let line = read(&mut app);
    typed(&mut app, "half typed");
    withdraw(&mut app, line);
    app.receive(Handoff::Line(Tone::Plain, "Job b1 exited.".into()))
        .unwrap();
    app.receive(Handoff::Answer("The job is done.\n".into()))
        .unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app).join("\n");
    assert!(said.contains("The job is done."), "{said}");
    assert!(pane(&app).contains("half typed"), "{}", pane(&app));

    let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Interrupt, "Ctrl+C stops the turn");
    assert!(pane(&app).contains("half typed"), "{}", pane(&app));

    enter(&mut app);
    assert!(pane(&app).contains("queued  half typed"), "{}", pane(&app));
    let mut next = read(&mut app);
    assert_eq!(next.try_recv().unwrap(), Typed::Line("half typed".into()));
}

/// A line the human gave the read just before it was withdrawn is never
/// lost or passed: it is the next read's, before one typed after it.
#[test]
fn a_line_given_as_the_read_is_withdrawn_is_the_next_reads() {
    let mut app = app(40, 10);
    let line = read(&mut app);
    typed(&mut app, "first");
    enter(&mut app);
    withdraw(&mut app, line);
    typed(&mut app, "second");
    enter(&mut app);
    let mut next = read(&mut app);
    assert_eq!(next.try_recv().unwrap(), Typed::Line("first".into()));
    let mut next = read(&mut app);
    assert_eq!(next.try_recv().unwrap(), Typed::Line("second".into()));
}

/// T57 B6: a line given to the read just before it was withdrawn, then a
/// stop (Ctrl+C or Esc), goes back into the composer with the lines typed
/// after it, oldest first, and never runs; with no stop between, it is the
/// next read's (the test above).
#[test]
fn a_line_given_as_the_read_is_withdrawn_then_stopped_goes_back_unrun() {
    for stop in [KeyCode::Char('c'), KeyCode::Esc] {
        let mut app = app(40, 10);
        let line = read(&mut app);
        typed(&mut app, "first");
        enter(&mut app);
        typed(&mut app, "second");
        enter(&mut app);
        let mods = match stop {
            KeyCode::Esc => KeyModifiers::NONE,
            _ => KeyModifiers::CONTROL,
        };
        assert_eq!(key(&mut app, stop, mods), Act::Interrupt, "{stop:?}");
        withdraw(&mut app, line);
        let mut next = read(&mut app);
        assert!(next.try_recv().is_err(), "{stop:?}: nothing runs");
        enter(&mut app);
        let back = Typed::Line("first\n\nsecond".into());
        assert_eq!(next.try_recv().unwrap(), back, "{stop:?}");
    }
}

/// Round 2 UI N5: a stop in an earlier turn does not count against a later
/// read: a line given to that read just before it was withdrawn, with no
/// stop since it opened, is still the next read's, never put back.
#[test]
fn a_stop_before_the_read_opened_leaves_its_line_the_next_reads() {
    let mut app = app(40, 10);
    typed(&mut app, "earlier");
    enter(&mut app);
    let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(act, Act::Interrupt, "an earlier turn stopped");
    let _ = app.composer.take();
    let line = read(&mut app);
    typed(&mut app, "first");
    enter(&mut app);
    withdraw(&mut app, line);
    let mut next = read(&mut app);
    assert_eq!(next.try_recv().unwrap(), Typed::Line("first".into()));
    assert!(app.composer.is_empty(), "nothing put back");
}
