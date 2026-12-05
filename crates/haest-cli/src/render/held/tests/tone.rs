//! A question is drawn in the tone its frame's level says: an approval as a
//! warning, a question that warns of nothing (an ANVIL block's, `/theme`'s)
//! plain, at its own terminal and by a watcher alike.

use super::*;

/// The terminal's own question `text`, asked at `level` and drawn at a
/// terminal that shows color: what stderr shows.
fn drawn_in(level: Level, text: &str) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, true);
        let (tell, _drawn) = oneshot::channel();
        let asked = Asked {
            kind: Kind::Question,
            tool: None,
        };
        let frame = wire_frame(1, Outbound::ask(text, level));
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
fn a_plain_question_sets_no_color_and_a_warning_does() {
    let text = "Theme 1-32 or a name: ";
    let plain = drawn_in(Level::Info, text);
    assert!(plain.contains(text), "{plain:?}");
    assert!(sgr_before(&plain, text).is_empty(), "{plain:?}");
    let warning = drawn_in(Level::Warning, text);
    assert!(!sgr_before(&warning, text).is_empty(), "{warning:?}");
}

/// A watcher warns of an approval that only the session's terminal answers
/// (no `approval`, the peers' ask id): its frame has no level, which reads
/// as `warning`, as does every question a haest of 0.11.1 or older asked.
#[test]
fn a_watcher_warns_of_an_approval_with_no_peer_ask() {
    let shown = watched(r#""text":"Allow Bash? rm -rf build\n[y]es / [a]lways / [N]o: ""#);
    assert!(shown.contains("Allow Bash?"), "{shown:?}");
    assert!(!sgr_before(&shown, "Allow Bash?").is_empty(), "{shown:?}");
}

/// A watcher draws another terminal's question as its frame says: an ANVIL
/// block's, which warns of nothing (`"level":"info"` on the wire), plain, as
/// that terminal draws it.
#[test]
fn a_watcher_draws_a_question_that_warns_of_nothing_plain() {
    let text = "Which color? 1-3: ";
    let shown = watched(&format!(r#""text":"{text}","level":"info""#));
    assert!(shown.contains(text), "{shown:?}");
    assert!(sgr_before(&shown, text).is_empty(), "{shown:?}");
}
