use std::time::Instant;

use haest::LoopEvent;

use crate::render::Renderer;

/// A user message with `text`, as the stream carries it.
fn user(text: &str) -> LoopEvent {
    LoopEvent::User {
        message: haest::UserMessage {
            content: text.into(),
            media: vec![],
            nudge: None,
        },
    }
}

/// What a watcher writes of the inputs `run` makes it see.
fn written(run: impl FnOnce(&mut Renderer<&mut Vec<u8>, &mut Vec<u8>>)) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run(&mut Renderer::new(&mut out, &mut err, false, false).watching());
    assert!(out.is_empty());
    String::from_utf8(err).unwrap()
}

/// A watcher that types into the conversation (`haest attach`) does not
/// see its own line twice; another terminal's input is still shown.
#[test]
fn a_watcher_does_not_echo_its_own_line_but_shows_anothers() {
    let shown = written(|r| {
        r.sent("1".into(), "mine".into());
        r.event(&user("theirs"), Instant::now());
        r.event(&user("mine"), Instant::now());
        // A slash command's input is what it expanded to.
        r.sent("2".into(), "/review a.rs".into());
        r.event(&user("Review a.rs carefully."), Instant::now());
        r.event(&user("mine"), Instant::now());
    });
    assert_eq!(shown, "❯ theirs\n❯ mine\n");
}

/// A line that came back changed (what the gate held rode in with it) is
/// written as it entered; the lines typed after it are not, whether they
/// enter before its request is answered (steered into its turn) or after.
/// Once answered it claims nothing: another terminal's same words show.
#[test]
fn a_line_that_came_back_changed_leaves_the_later_ones_unechoed() {
    let changed = "[held]\n\nfirst";
    let shown = written(|r| {
        r.sent("1".into(), "first".into());
        r.event(&user(changed), Instant::now());
        r.sent("2".into(), "second".into());
        r.event(&user("second"), Instant::now());
        r.replied("2");
        r.replied("1");
        r.event(&user("first"), Instant::now());
        r.sent("3".into(), "third".into());
        r.event(&user("third"), Instant::now());
    });
    assert_eq!(shown, format!("❯ {changed}\n❯ first\n"));
}

/// A slash command that ran no turn (`/model`) is answered with no input
/// entering: the next input, another terminal's, is written.
#[test]
fn a_command_that_ran_no_turn_claims_no_later_input() {
    let shown = written(|r| {
        r.sent("1".into(), "/model local:m".into());
        r.replied("1");
        r.event(&user("theirs"), Instant::now());
    });
    assert_eq!(shown, "❯ theirs\n");
}
