//! A question is drawn in the tone its asker gives it: an approval as a
//! warning, a question that warns of nothing (`/theme`'s) plain; one
//! nothing here answers, in the tone of what it asks.

use super::*;

/// The terminal's own question `text`, asked in `tone` and drawn at a
/// terminal that shows color: what stderr shows.
fn drawn_in(tone: Tone, text: &str) -> String {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    {
        let mut r = Renderer::new(&mut out, &mut err, false, true);
        let (tell, _drawn) = oneshot::channel();
        let asked = Asked {
            kind: Kind::Question,
            tool: None,
        };
        r.answering(ask_frame(1, text), tell, asked, false, tone);
        r.frame(&ask_frame(1, text), Instant::now());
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
    let plain = drawn_in(Tone::Plain, text);
    assert!(plain.contains(text), "{plain:?}");
    assert!(sgr_before(&plain, text).is_empty(), "{plain:?}");
    let warning = drawn_in(Tone::Warning, text);
    assert!(!sgr_before(&warning, text).is_empty(), "{warning:?}");
}

/// A question nothing on this terminal answers (a watcher's view of an
/// ANVIL question, or one given up before it was drawn) is a line in the
/// tone of what it asks: plain, but for an approval, which warns.
#[test]
fn a_question_nothing_here_answers_warns_only_for_an_approval() {
    let text = "Which environment? 1-2: ";
    let shown = |approval: Option<u64>| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        {
            let mut r = Renderer::new(&mut out, &mut err, false, true);
            let ask = Outbound::Ask {
                text: text.into(),
                approval,
            };
            r.frame(&wire_frame(1, ask), Instant::now());
        }
        String::from_utf8(err).unwrap()
    };
    let question = shown(None);
    assert!(question.contains(text), "{question:?}");
    assert!(sgr_before(&question, text).is_empty(), "{question:?}");
    let approval = shown(Some(7));
    assert!(!sgr_before(&approval, text).is_empty(), "{approval:?}");
}
