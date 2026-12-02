use serde_json::json;

use super::*;

#[test]
fn a_line_that_is_not_json_is_a_json_error() {
    assert!(matches!(decode("{not json"), Err(DecodeError::Json(_))));
}

/// The version is checked before the shape: a frame of another version
/// with a shape this end does not know is still a version error.
#[test]
fn another_version_is_refused_before_its_shape_is_read() {
    let r = decode_value(json!({"v": 99, "id": "x", "type": "nothing_known"}));
    assert!(matches!(
        r,
        Err(DecodeError::Version {
            got: 99,
            want: WIRE_V
        })
    ));
}

#[test]
fn a_frame_without_a_numeric_version_is_refused_as_that() {
    let r = decode_value(json!({"id": "x", "type": "turn", "text": "hi"}));
    assert!(matches!(r, Err(DecodeError::NoVersion)));
    let r = decode_value(json!({"v": "1", "id": "x", "type": "snapshot"}));
    assert!(matches!(r, Err(DecodeError::NoVersion)));
    assert!(matches!(
        decode_value(Value::Null),
        Err(DecodeError::NoVersion)
    ));
}

/// `events` without its fields asks for everything, once.
#[test]
fn events_defaults_to_everything_without_following() {
    let r = decode(r#"{"v":1,"id":"e","type":"events"}"#).unwrap();
    assert_eq!(
        r.request,
        Request::Events {
            after: 0,
            follow: false
        }
    );
}

#[test]
fn only_turns_controls_and_answers_need_command_access() {
    let turn = Request::turn("");
    let answer = Request::ApprovalAnswer {
        ask: 1,
        answer: Answer::Deny,
    };
    let control = Request::Control(Control::Clear);
    assert!(turn.needs_command() && answer.needs_command() && control.needs_command());
    let events = Request::Events {
        after: 0,
        follow: true,
    };
    assert!(!Request::Snapshot.needs_command() && !events.needs_command());
}

/// A side question decodes with its earlier exchanges, oldest first, and
/// without them as a thread of its own; a question is required.
#[test]
fn a_side_question_decodes_with_and_without_its_earlier_exchanges() {
    let line = r#"{"v":1,"id":"q","type":"side_question","question":"why?","history":[{"question":"what?","response":"this"},{"question":"where?","response":"here"}]}"#;
    let Request::SideQuestion { question, history } = decode(line).unwrap().request else {
        panic!("not a side question");
    };
    assert_eq!(question, "why?");
    let asked: Vec<(&str, &str)> = (history.iter())
        .map(|e| (e.question.as_str(), e.response.as_str()))
        .collect();
    assert_eq!(asked, [("what?", "this"), ("where?", "here")]);

    let alone = decode(r#"{"v":1,"id":"q","type":"side_question","question":"why?"}"#);
    let alone = alone.unwrap().request;
    assert!(matches!(alone, Request::SideQuestion { history, .. } if history.is_empty()));
    let none = decode(r#"{"v":1,"id":"q","type":"side_question"}"#);
    assert!(matches!(none, Err(DecodeError::Shape(_))));
}

/// A side question spends money: it needs command access.
#[test]
fn a_side_question_needs_command_access() {
    assert!(Request::side_question("why?").needs_command());
}

/// A verb reads only its own field: one it does not use is ignored, as
/// before; one it needs is required.
#[test]
fn a_control_reads_only_its_verbs_field() {
    let control = |line: &str| decode(line).map(|i| i.request);
    let interrupt =
        r#"{"v":1,"id":"x","type":"control","verb":"interrupt","model":"a:b","effort":"high"}"#;
    assert_eq!(
        control(interrupt).unwrap(),
        Request::Control(Control::Interrupt)
    );
    let set_model =
        r#"{"v":1,"id":"x","type":"control","verb":"set_model","model":"a:b","effort":"low"}"#;
    assert_eq!(
        control(set_model).unwrap(),
        Request::Control(Control::SetModel {
            model: "a:b".into()
        })
    );
    let rewind = r#"{"v":1,"id":"x","type":"control","verb":"rewind","session":"s","to":4}"#;
    assert_eq!(
        control(rewind).unwrap(),
        Request::Control(Control::Rewind {
            session: "s".into(),
            to: 4
        })
    );
    for refused in [
        r#"{"v":1,"id":"x","type":"control","verb":"set_model"}"#,
        r#"{"v":1,"id":"x","type":"control","verb":"rewind","session":"s"}"#,
        r#"{"v":1,"id":"x","type":"control","verb":"rewind","session":"s","to":"4"}"#,
        // The number alone names no message: a clear numbers from 1 again.
        r#"{"v":1,"id":"x","type":"control","verb":"rewind","to":4}"#,
        r#"{"v":1,"id":"x","type":"control","verb":"nope"}"#,
        r#"{"v":1,"id":"x","type":"control"}"#,
    ] {
        assert!(
            matches!(control(refused), Err(DecodeError::Shape(_))),
            "{refused}"
        );
    }
}
