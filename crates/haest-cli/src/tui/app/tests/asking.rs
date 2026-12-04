//! The terminal's question asked in the pane (`app/asking.rs`): which
//! keys answer it, which give no answer, and a hidden one never shown.

use super::*;

/// Its prompter waits for the answer: what it gets.
fn reply(app: &mut App<TestBackend>) -> oneshot::Receiver<Option<String>> {
    let (to, given) = oneshot::channel();
    app.receive(Handoff::Reply(to)).unwrap();
    given
}

/// Keys typed before an approval's question showed (typed ahead while the
/// turn ran) answer nothing; keys typed once it shows do. A paste too.
#[test]
fn keys_typed_before_an_approval_showed_do_not_answer_it() {
    let mut app = app(60, 12);
    let before = Instant::now();
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [n]o: ", false);
    let press = |app: &mut App<TestBackend>, code, at| {
        app.key(KeyEvent::new(code, KeyModifiers::NONE), at)
            .unwrap();
    };
    app.paste("yes", before);
    press(&mut app, KeyCode::Char('y'), before);
    press(&mut app, KeyCode::Enter, before);
    assert!(!app.replied(), "typed ahead, it answered:\n{}", pane(&app));

    app.draw(Instant::now()).unwrap();
    let after = Instant::now();
    press(&mut app, KeyCode::Char('n'), after);
    press(&mut app, KeyCode::Enter, after);
    let mut given = reply(&mut app);
    assert_eq!(given.try_recv().unwrap(), Some("n\n".to_owned()));
}

/// y then Ctrl+D at an approval in the pane answers nothing, as at the line
/// prompt (RS-INT-11, fail closed): Ctrl+D means leave, and only Enter ends
/// an answer.
#[test]
fn a_key_then_ctrl_d_at_an_approval_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [N]o: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "y");
    key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// Esc at a question in the pane gives no answer, as Ctrl+D: an empty line
/// would answer an ANVIL question with its defaults, a choice the human
/// never made. An approval given none is denied, as ever.
#[test]
fn esc_at_a_question_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "deploy: where to?\nType 1 to 2: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "2");
    key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// The terminal hangs up while an approval waits, a y typed to it: the
/// approval gets no answer (refused, as at a line prompt whose terminal
/// closed, RS-INT-11), and the turn waiting on it is interrupted.
#[test]
fn a_hang_up_at_an_approval_is_no_answer() {
    let mut app = app(60, 12);
    ask(&mut app, "Bash: rm -rf build\nAllow? [y]es / [N]o: ", false);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "y");
    assert_eq!(app.lost(), Act::Interrupt);
    assert_eq!(given.try_recv().unwrap(), None);
}

/// A hidden answer (an ANVIL `secret`) typed in the pane never shows, there
/// or in the transcript once answered, and reaches the question whole.
#[test]
fn a_hidden_answer_never_shows_in_the_pane() {
    let mut app = app(60, 12);
    ask(&mut app, "token: field 1 of 1\nToken: ", true);
    app.draw(Instant::now()).unwrap();
    let mut given = reply(&mut app);
    typed(&mut app, "s3cr3t");
    let shown = pane(&app);
    assert!(shown.contains("Token:"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    assert_eq!(given.try_recv().unwrap(), Some("s3cr3t\n".to_owned()));
    app.receive(Handoff::AskOver).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app).join("\n");
    assert!(said.contains("Token:"), "{said}");
    assert!(!said.contains("s3cr3t"), "{said}");
}

/// A secret typed, and Enter pressed, before its prompter waits for the
/// answer never shows either: the pane knows it is hidden from the
/// question's first draw, not from the wait one task later.
#[test]
fn a_secret_answered_before_its_prompter_waits_never_shows() {
    let mut app = app(60, 12);
    ask(&mut app, "token: field 1 of 1\nToken: ", true);
    app.draw(Instant::now()).unwrap();
    typed(&mut app, "s3cr3t");
    app.draw(Instant::now()).unwrap();
    let shown = pane(&app);
    key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
    let mut given = reply(&mut app);
    app.receive(Handoff::AskOver).unwrap();
    app.draw(Instant::now()).unwrap();
    let said = transcript(&app).join("\n");
    assert!(!shown.contains("s3cr3t"), "shown as typed:\n{shown}");
    assert!(!said.contains("s3cr3t"), "in the transcript:\n{said}");
    assert_eq!(given.try_recv().unwrap(), Some("s3cr3t\n".to_owned()));
}
