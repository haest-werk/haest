//! What the stop and the conversation give back goes into the composer:
//! lines typed while a turn ran, texts sent that came back unread, in the
//! order sent, around the draft and an older line Up shows (T57).

use super::*;

/// Lines typed while a turn runs, then Ctrl+C: the stop, and the lines go
/// back into the composer in the order typed, in front of what is being
/// written, the caret where the human was typing; none reaches the prompt.
/// Without the stop they are the prompt's next lines.
#[test]
fn lines_typed_while_a_turn_runs_go_back_into_the_composer_at_the_stop() {
    for stop in [true, false] {
        let mut app = app(40, 12);
        for line in ["first", "second"] {
            typed(&mut app, line);
            enter(&mut app);
        }
        typed(&mut app, "now");
        key(&mut app, KeyCode::Left, KeyModifiers::NONE);
        let mut line = if stop {
            let act = key(&mut app, KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert_eq!(act, Act::Interrupt);
            assert!(!pane(&app).contains("waiting"), "{}", pane(&app));
            typed(&mut app, "X");
            read(&mut app)
        } else {
            read(&mut app)
        };
        if stop {
            assert!(line.try_recv().is_err(), "nothing reached the prompt");
            enter(&mut app);
            let back = Typed::Line("first\n\nsecond\n\nnoXw".into());
            assert_eq!(line.try_recv().unwrap(), back);
        } else {
            assert_eq!(line.try_recv().unwrap(), Typed::Line("first".into()));
        }
    }
}

/// Text the conversation gave back unread goes into the composer in front
/// of what is written, the caret where it was; it is not sent.
#[test]
fn text_given_back_goes_into_the_composer_unsent() {
    let mut app = app(40, 10);
    typed(&mut app, "later");
    let text = "typed before".to_owned();
    app.request(Request::GiveBack { sent: 1, text }).unwrap();
    typed(&mut app, "!");
    let mut line = read(&mut app);
    assert!(line.try_recv().is_err(), "nothing was sent");
    enter(&mut app);
    let back = Typed::Line("typed before\n\nlater!".into());
    assert_eq!(line.try_recv().unwrap(), back);
}

/// T57 B8: texts given back by replies of their own go into the composer in
/// the order they were sent, whichever came first, in front of a draft in
/// more than one byte a character, the caret where the human was in it;
/// nothing is sent.
#[test]
fn texts_given_back_one_by_one_keep_the_order_sent() {
    for back in [[(1, "ett"), (2, "två")], [(2, "två"), (1, "ett")]] {
        let mut app = app(40, 10);
        typed(&mut app, "héj");
        key(&mut app, KeyCode::Left, KeyModifiers::NONE);
        for (sent, text) in back {
            let text = text.to_owned();
            app.request(Request::GiveBack { sent, text }).unwrap();
        }
        typed(&mut app, "!");
        let mut line = read(&mut app);
        assert!(line.try_recv().is_err(), "nothing was sent");
        enter(&mut app);
        let given = Typed::Line("ett\n\ntvå\n\nhé!j".into());
        assert_eq!(line.try_recv().unwrap(), given, "{back:?}");
    }
}

/// T57 B6: Esc while a turn runs stops it as Ctrl+C does: the lines typed
/// meanwhile go back into the composer, unrun. At the prompt Esc does
/// nothing.
#[test]
fn esc_while_a_turn_runs_stops_it_and_gives_the_lines_back() {
    let mut app = app(40, 10);
    typed(&mut app, "ahead");
    enter(&mut app);
    typed(&mut app, "half");
    assert_eq!(
        key(&mut app, KeyCode::Esc, KeyModifiers::NONE),
        Act::Interrupt
    );
    let mut line = read(&mut app);
    assert!(line.try_recv().is_err(), "nothing runs");
    assert_eq!(
        key(&mut app, KeyCode::Esc, KeyModifiers::NONE),
        Act::Nothing
    );
    enter(&mut app);
    let back = Typed::Line("ahead\n\nhalf".into());
    assert_eq!(line.try_recv().unwrap(), back);
}

/// Round 2 U-B2: the human typed a draft and went Up to an older line when
/// text comes back into the composer (the lines typed while a turn ran, at
/// the stop; a text the conversation gave back): it goes in front of the
/// draft, not of the older line, and the draft is kept. Without Up the same.
#[test]
fn text_coming_back_while_up_shows_an_older_line_keeps_the_draft() {
    for up in [true, false] {
        for stop in [true, false] {
            let mut app = app(40, 12);
            app.request(Request::Remember("older".into())).unwrap();
            if stop {
                typed(&mut app, "ahead");
                enter(&mut app);
            }
            typed(&mut app, "draft");
            if up {
                key(&mut app, KeyCode::Up, KeyModifiers::NONE);
                assert!(pane(&app).contains("older"), "{}", pane(&app));
            }
            let front = if stop {
                let esc = key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
                assert_eq!(esc, Act::Interrupt);
                "ahead"
            } else {
                let text = "sent".to_owned();
                app.request(Request::GiveBack { sent: 1, text }).unwrap();
                "sent"
            };
            let mut line = read(&mut app);
            assert!(line.try_recv().is_err(), "nothing runs");
            enter(&mut app);
            let back = Typed::Line(format!("{front}\n\ndraft"));
            assert_eq!(line.try_recv().unwrap(), back, "up {up}, stop {stop}");
        }
    }
}

/// Round 3 U2: the human went Up to an older line and edited it when text
/// comes back: the edit is what they are writing now, so it stays, the
/// draft from before Up after it, and what came back goes in front.
#[test]
fn text_coming_back_after_an_older_line_was_edited_keeps_the_edit_and_the_draft() {
    for stop in [true, false] {
        let mut app = app(60, 12);
        app.request(Request::Remember("fix tests".into())).unwrap();
        if stop {
            typed(&mut app, "ahead");
            enter(&mut app);
        }
        typed(&mut app, "draft");
        key(&mut app, KeyCode::Up, KeyModifiers::NONE);
        typed(&mut app, " in core");
        let front = if stop {
            let esc = key(&mut app, KeyCode::Esc, KeyModifiers::NONE);
            assert_eq!(esc, Act::Interrupt);
            "ahead"
        } else {
            let text = "sent".to_owned();
            app.request(Request::GiveBack { sent: 1, text }).unwrap();
            "sent"
        };
        let mut line = read(&mut app);
        enter(&mut app);
        let back = Typed::Line(format!("{front}\n\ndraft\n\nfix tests in core"));
        assert_eq!(line.try_recv().unwrap(), back, "stop {stop}");
    }
}

/// Round 4 UI N3: a text given back, then Up and an edit of an older line,
/// then a second text given back: the second goes after the first, in the
/// order sent, and the edit after them both. The edit went in front of the
/// draft that began with the first, so the second went in front of all:
/// "B, edit, A".
#[test]
fn texts_given_back_around_an_edited_older_line_keep_the_order_sent() {
    let mut app = app(60, 12);
    app.request(Request::Remember("fix tests".into())).unwrap();
    let text = "A".to_owned();
    app.request(Request::GiveBack { sent: 1, text }).unwrap();
    key(&mut app, KeyCode::Up, KeyModifiers::NONE);
    typed(&mut app, " X");
    let text = "B".to_owned();
    app.request(Request::GiveBack { sent: 2, text }).unwrap();
    let mut line = read(&mut app);
    enter(&mut app);
    let back = Typed::Line("A\n\nB\n\nfix tests X".into());
    assert_eq!(line.try_recv().unwrap(), back);
}
