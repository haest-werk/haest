//! A question is drawn as its frame's `kind` says: an approval as a warning,
//! a question that warns of nothing (an ANVIL block's, `/theme`'s) plain, at
//! its own terminal and by a watcher alike.

use super::*;

/// The terminal's own question `text`, a `kind` of question, drawn at a
/// terminal that shows color: what stderr shows.
fn drawn_as(kind: AskKind, text: &str) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, true);
        let (tell, _drawn) = oneshot::channel();
        let asked = Asked { kind, tool: None };
        let frame = wire_frame(1, Outbound::Ask(Question::new(text, kind)));
        r.answering(frame.clone(), tell, asked, false);
        r.frame(&frame, Instant::now());
    }
    String::from_utf8(err).unwrap()
}

/// What a watcher (`haest ctl events`, `haest attach`) shows of the ask
/// `{"type":"ask",...}` whose fields after its `type` are `fields`, at a
/// terminal that shows color.
fn watched(fields: &str) -> String {
    let line =
        format!(r#"{{"v":1,"sid":"s","seq":1,"ts":0,"path":["main"],"type":"ask",{fields}}}"#);
    let frame: haest::session::Frame = serde_json::from_str(&line).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, true).watching();
        r.frame(&frame, Instant::now());
    }
    String::from_utf8(err).unwrap()
}

/// The SGR parameters `shown` sets before `text`.
fn sgr_before(shown: &str, text: &str) -> Vec<String> {
    let before = &shown[..shown.find(text).unwrap()];
    before
        .split("\x1b[")
        .skip(1)
        .filter_map(|seq| seq.split_once('m').map(|(p, _)| p.to_owned()))
        .collect()
}

#[test]
fn a_plain_question_sets_no_color_and_a_permission_does() {
    let text = "Theme 1-32 or a name: ";
    let plain = drawn_as(AskKind::Question, text);
    assert!(plain.contains(text), "{plain:?}");
    assert!(sgr_before(&plain, text).is_empty(), "{plain:?}");
    let warning = drawn_as(AskKind::Permission, text);
    assert!(!sgr_before(&warning, text).is_empty(), "{warning:?}");
}

/// A watcher warns of an approval that only the session's terminal answers
/// (no `approval`, the peers' ask id): its frame has no `kind`, which reads
/// as `permission`, as does every question a haest of 0.11.1 or older asked.
#[test]
fn a_watcher_warns_of_an_approval_with_no_peer_ask() {
    let shown = watched(r#""text":"Allow Bash? rm -rf build\n[y]es / [a]lways / [N]o: ""#);
    assert!(shown.contains("Allow Bash?"), "{shown:?}");
    assert!(!sgr_before(&shown, "Allow Bash?").is_empty(), "{shown:?}");
}

/// A watcher draws another terminal's question as its frame says: an ANVIL
/// block's, which warns of nothing (`"kind":"question"` on the wire), plain,
/// as that terminal draws it.
#[test]
fn a_watcher_draws_a_question_that_warns_of_nothing_plain() {
    let text = "Which color? 1-3: ";
    let shown = watched(&format!(r#""text":"{text}","kind":"question""#));
    assert!(shown.contains(text), "{shown:?}");
    assert!(sgr_before(&shown, text).is_empty(), "{shown:?}");
}

/// An ask of a kind a newer haest asks is drawn, and warns: nothing a
/// watcher cannot place is dropped, or shown as harmless.
#[test]
fn a_watcher_warns_of_an_ask_of_a_kind_it_does_not_know() {
    let shown = watched(r#""text":"Pay $40? ","kind":"something-new""#);
    assert!(shown.contains("Pay $40? "), "{shown:?}");
    assert!(!sgr_before(&shown, "Pay $40? ").is_empty(), "{shown:?}");
}
