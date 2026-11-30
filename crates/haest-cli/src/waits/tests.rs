use super::*;
use crate::args::parse_from;

#[test]
fn wake_takes_an_event_and_a_json_or_text_payload_and_needs_resume() {
    let wake = |v: &str| {
        let cli = parse_from(["haest", "--resume", "s1", "--wake", v]).unwrap();
        cli.args.wake.event().unwrap()
    };
    assert_eq!(wake("go"), ("go".to_string(), Value::Null));
    let json = serde_json::json!({"build": 7});
    assert_eq!(wake(r#"deploy={"build":7}"#), ("deploy".to_string(), json));
    assert_eq!(wake("deploy=done=ok").1, Value::String("done=ok".into()));
    assert_eq!(wake("n=7").1, Value::String("7".into()));
    assert!(
        parse_from(["haest", "--wake", "go"]).is_err(),
        "--wake needs --resume"
    );
}

/// Text that reads as a number, a bool or null stays the text: a
/// version, a count with zeros, a word. JSON is an object, an array or
/// a string; one that does not parse is text too.
#[test]
fn a_payload_is_json_only_when_it_starts_as_an_object_an_array_or_a_string() {
    let text = |t: &str| Value::String(t.into());
    for t in [
        "1.10",
        "1e5",
        "12345678901234567890123",
        "0e12",
        "true",
        "null",
        "{oops",
    ] {
        assert_eq!(payload_of(Some(t)), text(t), "{t}");
    }
    assert_eq!(payload_of(Some(r#"{"a":1}"#)), serde_json::json!({"a": 1}));
    assert_eq!(payload_of(Some(" [1, 2]")), serde_json::json!([1, 2]));
    assert_eq!(payload_of(Some(r#""done""#)), text("done"));
    assert_eq!(payload_of(None), Value::Null);
}

/// A word a POSIX shell takes as it is: plain marks, single-quoted
/// spans, and `\'` between them.
fn pastes(word: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_.:/=-".contains(c);
    let (mut quoted, mut escaped) = (false, false);
    for c in word.chars() {
        match (quoted, escaped, c) {
            (false, true, '\'') => escaped = false,
            (_, true, _) => return false,
            (_, false, '\'') => quoted = !quoted,
            (false, false, '\\') => escaped = true,
            (true, false, _) => {}
            (false, false, c) if plain(c) => {}
            _ => return false,
        }
    }
    !quoted && !escaped
}

/// Every command the hint prints pastes into a shell as it is, the
/// payload's form too; an event recorded before Wait refused odd names
/// is quoted.
#[test]
fn the_commands_the_hint_prints_paste_into_a_shell_as_they_are() {
    for event in ["deploy.done", "deploy done; touch /tmp/x", "it's"] {
        let hint = waits_hint("s1", Some(60_000), Some(event));
        let commands: Vec<&str> = hint
            .match_indices("haest --resume")
            .map(|(at, _)| {
                let rest = &hint[at..];
                &rest[..rest.find(" -p").expect("each ends with -p") + 3]
            })
            .collect();
        assert_eq!(commands.len(), 3, "{hint}");
        for command in commands {
            let words = shell_words(command);
            assert!(words.iter().all(|w| pastes(w)), "{command}");
        }
        assert!(hint.contains("=PAYLOAD'"), "{hint}");
    }
}

/// `command` split into words as a shell would, quotes kept.
fn shell_words(command: &str) -> Vec<String> {
    let (mut words, mut word) = (Vec::new(), String::new());
    let (mut quoted, mut escaped) = (false, false);
    for c in command.chars() {
        match c {
            _ if escaped => {
                escaped = false;
                word.push(c);
            }
            '\\' if !quoted => {
                escaped = true;
                word.push(c);
            }
            '\'' => {
                quoted = !quoted;
                word.push(c);
            }
            ' ' if !quoted => words.extend((!word.is_empty()).then(|| std::mem::take(&mut word))),
            c => word.push(c),
        }
    }
    words.extend((!word.is_empty()).then_some(word));
    words
}
