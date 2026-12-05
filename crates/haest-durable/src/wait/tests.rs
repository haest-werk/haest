//! The Wait tool's input, and what a resumed run answers it with.

use serde_json::json;

use super::*;

fn input(v: Value) -> JsonMap {
    v.as_object().cloned().unwrap()
}

fn waiting(until: Option<u64>, event: Option<&str>) -> WaitState {
    WaitState::Waiting {
        until,
        event: event.map(String::from),
        reason: "the build".into(),
    }
}

fn answer(call: ResumeCall) -> ToolOutput {
    match call {
        ResumeCall::Answer(out) => out,
        other => panic!("an answer: {other:?}"),
    }
}

#[test]
fn reads_a_time_or_an_event_and_refuses_neither() {
    let now = 1_000_000;
    let (until, event, reason) = asked(&input(json!({"seconds": 20, "reason": "x"})), now).unwrap();
    assert_eq!(
        (until, event, reason.as_str()),
        (Some(1_020_000), None, "x")
    );
    let at = asked(
        &input(json!({"until": "1970-01-01T00:20:00Z", "event": "go", "reason": "x"})),
        now,
    );
    assert_eq!(at.unwrap().0, Some(1_200_000));
    let event = asked(&input(json!({"event": "go", "reason": "x"})), now).unwrap();
    assert_eq!(event.1.as_deref(), Some("go"));
    for bad in [
        json!({"reason": "x"}),
        json!({"seconds": 1, "until": "1970-01-01T00:20:00Z", "reason": "x"}),
        json!({"seconds": -1, "reason": "x"}),
        json!({"until": "soon", "reason": "x"}),
    ] {
        assert!(
            matches!(asked(&input(bad.clone()), now), Err(ToolError::Input(_))),
            "{bad}"
        );
    }
}

/// The wait is over: the call is answered (not open, not an error).
fn over(out: &ToolOutput) {
    assert!(!out.waits && !out.is_error, "{out:?}");
}

#[test]
fn a_wait_whose_time_came_answers_with_the_time() {
    let out = answer(resumed(&[waiting(Some(10_000), None)], 10_500));
    over(&out);
    assert!(out.content.contains("1970-01-01T00:00:10.000Z"), "{out:?}");
    let late = answer(resumed(&[waiting(Some(10_000), None)], 70_000));
    over(&late);
    // It says how late, as a span of the time between.
    let how_late = crate::time::span(60_000);
    assert!(late.content.contains(&how_late), "{late:?}");
}

#[test]
fn a_wait_whose_time_has_not_come_waits_again() {
    let out = answer(resumed(&[waiting(Some(10_000), Some("go"))], 9_000));
    assert!(out.waits && !out.is_error, "{out:?}");
    for part in ["1970-01-01T00:00:10.000Z", "\"go\"", "the build"] {
        assert!(out.content.contains(part), "{part}: {out:?}");
    }
}

#[test]
fn an_event_or_a_message_answers_with_what_woke_it() {
    let event = WaitState::Event {
        event: "go".into(),
        payload: json!({"build": 7}),
    };
    let out = answer(resumed(&[waiting(None, Some("go")), event], 0));
    over(&out);
    assert!(out.content.contains(r#"{"build":7}"#), "{out:?}");
    let bare = WaitState::Event {
        event: "go".into(),
        payload: Value::Null,
    };
    let bare = answer(resumed(&[waiting(None, Some("go")), bare], 0));
    over(&bare);
    assert!(
        bare.content.contains("\"go\"") && !bare.content.contains("null"),
        "{bare:?}"
    );
    let message = answer(resumed(
        &[waiting(Some(10_000), None), WaitState::Message],
        0,
    ));
    over(&message);
}

/// A message that ended a wait early: the model hears that what it waited
/// for has not come, and that a Wait call waits for it again.
#[test]
fn a_wait_a_message_ended_says_what_has_not_come_and_how_to_wait_again() {
    let early = |until, event| answer(resumed(&[waiting(until, event), WaitState::Message], 0));
    let event = early(None, Some("deploy")).content;
    // What has not come, and the tool that waits for it again.
    let again = |text: &str| text.contains(WAIT_TOOL_NAME);
    assert!(event.contains("\"deploy\"") && again(&event), "{event}");
    let time = early(Some(10_000), None).content;
    assert!(
        time.contains("1970-01-01T00:00:10.000Z") && again(&time),
        "{time}"
    );
    let both = early(Some(10_000), Some("deploy")).content;
    assert!(
        both.contains("\"deploy\"") && both.contains("00:00:10"),
        "{both}"
    );
}

/// A record a newer haest wrote on the call's behalf, of a kind this one
/// does not know, ended the wait: the call says it ended, what it waited
/// for, and how to wait again. It made all of the call's records fail to
/// read, and the call was answered as interrupted.
#[test]
fn a_wait_a_newer_haest_ended_says_it_ended_and_how_to_wait_again() {
    let key = haest_core::run::RunKey::new("s1/1").effect_key("w1");
    let record = |state: WaitState| ToolRecord::new(key.clone(), "w1", json!(state));
    let newer = json!({"wait": "cancelled", "by": "a newer haest"});
    let call = ToolCall {
        id: "w1".into(),
        name: WAIT_TOOL_NAME.into(),
        input: JsonMap::new(),
    };
    let records = [
        record(waiting(None, Some("deploy"))),
        ToolRecord::new(key.clone(), "w1", newer),
    ];
    let resumed = WaitTool.on_resume_call(&call, &records);
    let out = answer(resumed.expect("the records read"));
    over(&out);
    // What a newer haest's end says, not a message's.
    assert_eq!(out.content, ended_by_newer(None, Some("deploy")));
    let said = out.content;
    let again = said.contains(WAIT_TOOL_NAME);
    assert!(said.contains("\"deploy\"") && again, "{said}");
    // A record of a kind this haest knows that does not read still fails.
    let broken = ToolRecord::new(key, "w1", json!({"wait": "event"}));
    assert!(WaitTool.on_resume_call(&call, &[broken]).is_err());
}

/// A newer haest's kind of record is never written here: writing one fails.
#[test]
fn a_newer_haests_record_is_never_written() {
    assert!(serde_json::to_value(WaitState::Newer).is_err());
}

/// A wake this haest reads wins over one a newer haest recorded, wherever
/// it is: the first one won, and a newer record before the event hid the
/// event and its payload.
#[test]
fn a_known_wake_wins_over_a_newer_haests() {
    let event = WaitState::Event {
        event: "go".into(),
        payload: json!({"build": 7}),
    };
    let states = [waiting(None, Some("go")), WaitState::Newer, event];
    let out = answer(resumed(&states, 0));
    over(&out);
    assert!(out.content.contains(r#"{"build":7}"#), "{out:?}");
}

#[test]
fn a_wait_cut_off_before_it_recorded_is_reported() {
    assert!(matches!(resumed(&[], 0), ResumeCall::Report));
}

#[test]
fn keeps_the_record_shape() {
    let v = serde_json::to_value(waiting(Some(5), Some("go"))).unwrap();
    assert_eq!(
        v,
        json!({"wait": "waiting", "until": 5, "event": "go", "reason": "the build"})
    );
}

#[test]
fn reads_seconds_as_the_other_tools_read_a_number() {
    let now = 1_000_000;
    let asked = |v: Value| asked(&input(v), now);
    // A model that leaves a field out as null, or sends a number as text.
    let null = asked(json!({"event": "go", "seconds": null, "reason": "x"})).unwrap();
    assert_eq!((null.0, null.1.as_deref()), (None, Some("go")));
    let both = asked(json!({"seconds": null, "until": "1970-01-01T00:20:00Z", "reason": "x"}));
    assert_eq!(both.unwrap().0, Some(1_200_000));
    let text = asked(json!({"seconds": "60", "reason": "x"})).unwrap();
    assert_eq!(text.0, Some(1_060_000));
    // So far off the sum would not fit: as far as a time goes.
    let far = asked(json!({"seconds": 1.9e16, "reason": "x"})).unwrap();
    assert_eq!(far.0, Some(u64::MAX));
}

/// An event is a name a shell, `--wake EVENT=PAYLOAD` and a log line take
/// as it is: letters, digits and `_ . : -`.
#[test]
fn an_event_is_a_name_of_letters_digits_and_a_few_marks() {
    let asked = |event: &str| asked(&input(json!({"event": event, "reason": "x"})), 0);
    for ok in ["deploy", "deploy.done", "build:42", "ci_run-7"] {
        assert_eq!(asked(ok).unwrap().1.as_deref(), Some(ok));
    }
    for bad in [
        "deploy done; touch /tmp/x",
        "build=done",
        "$(id)",
        "it's",
        "fertig✓",
    ] {
        assert!(matches!(asked(bad), Err(ToolError::Input(_))), "{bad}");
    }
}
