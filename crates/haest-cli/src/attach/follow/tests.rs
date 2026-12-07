use super::*;

/// Lines given back come out in the order this terminal sent them (their
/// requests' ids), whatever order their replies came in, joined by blank
/// lines; then nothing is left.
#[test]
fn lines_given_back_come_out_in_the_order_sent() {
    let back = GivenBack::default();
    assert_eq!(back.take(), None);
    back.push("10", "second".into());
    back.push("9", "first".into());
    assert_eq!(back.take().as_deref(), Some("first\n\nsecond"));
    assert_eq!(back.take(), None);
}

/// A reply hands back the line its request sent, once; a request that
/// sent no line (a command) hands back nothing.
#[test]
fn a_reply_hands_back_the_line_its_request_sent() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut term = crate::render::Renderer::new(&mut out, &mut err, false, false).watching();
    term.sent("1".into(), "typed".into());
    assert_eq!(term.replied("2"), None);
    assert_eq!(term.replied("1").as_deref(), Some("typed"));
    assert_eq!(term.replied("1"), None);
}
