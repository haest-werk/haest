//! What of the stream's text (a person's, the model's, a tool's) shows as
//! its escape: whatever could reorder or hide part of it, and nothing else.
//!
//! "Whatever" is what haest-mods' `inert` escapes, as haest-cli's stream
//! does: control characters but a newline and a tab, bidi controls and
//! zero-width characters. U+3164 (the Hangul filler) and the Unicode tag
//! characters are outside it, so no test here holds them: a follow-up card
//! tracks extending `inert` for the CLI and the GUI together.

use super::*;

/// A bidi override, a bidi isolate, a C1 control, a zero-width joiner and a
/// NUL, each between two letters.
const HOSTILE: &str = "a\u{202e}b\u{2066}c\u{85}d\u{200d}e\0f";

/// What each shows as.
const ESCAPES: [&str; 5] = [r"\u{202e}", r"\u{2066}", r"\u{85}", r"\u{200d}", r"\u{0}"];

/// Ordinary text: markdown, a nested list, accents, CJK, an emoji and
/// blank lines. Nothing in it is drawn differently from what was written.
const NORMAL: &str = "# Title\n\n- *item* `code`\n  - nested, café, 日本語, 👍\n\n> quoted";

/// Every text of `s`'s main stream a view draws as the model's, a person's
/// or a tool's words: a person's line, an answer, thinking, a tool's
/// result, the guard's nudge and a notice.
fn drawn(s: &SessionModel) -> Vec<String> {
    let mut texts = Vec::new();
    for kind in kinds(s.stream(MAIN).unwrap()) {
        match kind {
            ItemKind::User { text }
            | ItemKind::Answer { text, .. }
            | ItemKind::Thinking { text, .. }
            | ItemKind::Guard { text }
            | ItemKind::Notice { text, .. } => texts.push(text.clone()),
            ItemKind::Tool(card) => texts.extend(card.result.clone()),
            _ => {}
        }
    }
    texts
}

/// `scenario` run on `x` shows `x`'s hostile characters as their escapes,
/// and `texts` of them; run on ordinary text it changes nothing.
fn check(texts: usize, scenario: impl Fn(&str) -> SessionModel) {
    let shown = drawn(&scenario(HOSTILE));
    assert_eq!(shown.len(), texts, "{shown:?}");
    for text in &shown {
        assert!(!text.contains(['\u{202e}', '\u{2066}', '\u{85}', '\u{200d}', '\0']));
        for escape in ESCAPES {
            assert!(text.contains(escape), "{escape} in {text:?}");
        }
    }
    let plain = drawn(&scenario(NORMAL));
    assert_eq!(plain, vec![NORMAL; texts]);
}

/// A person's line, and the model's thinking and answer as they stream in
/// (two deltas each, so each is appended to a text that is already there).
#[test]
fn a_streaming_texts_shows_what_could_hide_part_of_it() {
    check(3, |x| {
        let middle = x
            .char_indices()
            .nth(x.chars().count() / 2)
            .map_or(0, |(i, _)| i);
        let (head, tail) = x.split_at(middle);
        let thought = |text: &str| LoopEvent::ThinkingDelta { text: text.into() };
        let said = |text: &str| LoopEvent::TextDelta { text: text.into() };
        let mut s = session();
        let events = vec![
            user(x),
            model_start(),
            thought(head),
            thought(tail),
            said(head),
            said(tail),
        ];
        feed(&mut s, events);
        s
    });
}

/// The model call's whole answer (which replaces its deltas), a tool's
/// result and the guard's nudge.
#[test]
fn a_whole_answers_text_shows_what_could_hide_part_of_it() {
    check(5, |x| {
        let tool = call("c1", "Read", json!({"path": "/x"}));
        let parts = vec![thinking(x), text(x), AssistantPart::ToolCall(tool.clone())];
        let mut s = session();
        let events = vec![
            user(x),
            model_start(),
            answer(parts, Usage::default()),
            result(&tool, x, false, 5),
            LoopEvent::Guard { text: x.into() },
        ];
        feed(&mut s, events);
        s
    });
}

/// The same, as `history` rebuilds the stream from the conversation's
/// messages after a gap.
#[test]
fn a_histories_text_shows_what_could_hide_part_of_it() {
    check(4, |x| {
        let mut said = AssistantMessage::start("p", "m");
        said.content = vec![thinking(x), text(x)];
        let messages = vec![
            Message::user(x),
            Message::Assistant(said),
            Message::Tool(ToolResultMessage {
                tool_call_id: "c1".into(),
                tool_name: "Read".into(),
                content: x.into(),
                is_error: false,
                media: Vec::new(),
            }),
        ];
        let mut s = session();
        s.apply_history(1, &messages);
        s
    });
}

/// A notice from the wire (a mod's words from a tool, a provider's error
/// body) and a line the window says itself (a refusal's reason, which a
/// haest's reply gave).
#[test]
fn a_notices_text_shows_what_could_hide_part_of_it() {
    check(2, |x| {
        let mut s = session();
        let notice = Outbound::Notice {
            level: Level::Warning,
            text: x.into(),
        };
        s.apply(&frame(1, 1, main_path(), notice));
        s.note(NoticeLevel::Error, x.into());
        s
    });
}

/// A tab in a file the model reads or writes is a tab, not a word break
/// to be marked: code keeps its layout.
#[test]
fn code_keeps_its_tabs() {
    let code = "fn main() {\n\tprintln!(\"hi\");\n}";
    let tool = call("c1", "Read", json!({"path": "/x"}));
    let mut s = session();
    let parts = vec![text(code), AssistantPart::ToolCall(tool.clone())];
    let events = vec![
        user(code),
        model_start(),
        answer(parts, Usage::default()),
        result(&tool, code, false, 5),
    ];
    feed(&mut s, events);
    assert_eq!(drawn(&s), vec![code; 3]);
}
