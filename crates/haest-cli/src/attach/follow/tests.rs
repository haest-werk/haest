use std::time::Instant;

use haest::UserMessage;

use super::*;
use crate::render::Renderer;

/// A reply to request `id` refusing it `unread`.
fn unread_reply(id: &str) -> Reply {
    Reply::refused(id, "unread").with_code(UNREAD).into()
}

/// Lines given back come out in the order this terminal sent them (each
/// with its place in that order), whatever order their replies came in;
/// then nothing is left. A reply that is no `unread` refusal, or to a
/// request that sent no line (a command), gives nothing back.
#[test]
fn lines_given_back_come_out_in_the_order_sent() {
    let back = Unread::default();
    assert_eq!(back.take(), []);
    back.sent("9", "first".into());
    back.sent("10", "second".into());
    back.sent("11", "ran".into());
    back.replied(&unread_reply("10"));
    back.replied(&unread_reply("9"));
    back.replied(&Reply::done("11"));
    back.replied(&unread_reply("12"));
    // Refused for another reason, or for none given: it ran, or is gone.
    back.sent("13", "held".into());
    back.replied(&Reply::refused("13", "held").with_code("held").into());
    back.sent("14", "refused".into());
    back.replied(&Reply::refused("14", "no").into());
    let lines = [(0, "first".to_owned()), (1, "second".to_owned())];
    assert_eq!(back.take(), lines);
    assert_eq!(back.take(), []);
}

/// T57 B5: a line comes back unread even when an input with its text
/// ended the terminal's wait for it before the reply came: another
/// terminal's line with the same words, or a slash command's input that
/// no line claimed. The terminal's copy only says what not to write again.
#[test]
fn a_line_whose_echo_wait_an_input_ended_still_comes_back() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut term = Renderer::new(&mut out, &mut err, false, false).watching();
    let back = Unread::default();
    for (id, line) in [("1", "same"), ("2", "/review a.rs")] {
        back.sent(id, line.to_owned());
        term.sent(id.to_owned(), line.to_owned());
    }
    // Another terminal's line, then one no line claims: each ends a wait.
    for input in ["same", "theirs"] {
        let message = UserMessage {
            content: input.into(),
            media: vec![],
            nudge: None,
        };
        term.event(&LoopEvent::User { message }, Instant::now());
    }
    for id in ["1", "2"] {
        term.replied(id);
        back.replied(&unread_reply(id));
    }
    let lines = [(0, "same".to_owned()), (1, "/review a.rs".to_owned())];
    assert_eq!(back.take(), lines);
}
