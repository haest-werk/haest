//! What a watching terminal (`haest attach`) draws of the input it did not
//! type.

use super::*;

#[test]
fn a_watcher_sees_the_input_a_terminal_does_not_echo() {
    let user = LoopEvent::User {
        message: haest::UserMessage::new("fix the test"),
    };
    let (_, err) = render(false, std::slice::from_ref(&user));
    assert!(err.is_empty(), "the human typed it: {err}");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, false)
        .watching()
        .event(&user, Instant::now());
    assert_eq!(String::from_utf8(err).unwrap(), "❯ fix the test\n");
}

/// Another terminal's answer to an ANVIL block reaches a watcher as the
/// block it answered, not as the frame and the tag the model reads.
#[test]
fn a_watcher_sees_an_anvil_answer_as_the_block_it_answered() {
    let stamp = "<stamp block=\"env\" kind=\"choice\" value=\"prod\" label=\"Production\">I picked Production.</stamp>";
    let user = LoopEvent::User {
        message: haest::UserMessage::new(crate::anvil::tests::sent(stamp)),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    Renderer::new(&mut out, &mut err, false, false)
        .watching()
        .event(&user, Instant::now());
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "❯ answered env: I picked Production.\n"
    );
}
