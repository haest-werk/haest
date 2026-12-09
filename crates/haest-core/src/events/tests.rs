use serde_json::Value;

use super::*;
use crate::{
    messages::{MediaKind, MediaPart},
    testing::{text_answer, tool_answer},
};

/// A sink that keeps the numbers it was told.
#[derive(Default)]
struct Numbers(Vec<Option<u64>>);

impl EventSink for Numbers {
    fn emit(&mut self, _ev: LoopEvent) {
        self.0.push(None);
    }
    fn emit_numbered(&mut self, _ev: LoopEvent, number: u64) {
        self.0.push(Some(number));
    }
}

/// A sink that reads no numbers takes a numbered event as a plain one;
/// the loop's own wrapper hands the number on to one that does.
#[test]
fn a_numbered_event_reaches_a_plain_sink_and_keeps_its_number_through_forward() {
    let mut plain = Vec::new();
    plain.emit_numbered(LoopEvent::Guard { text: "g".into() }, 3);
    assert!(matches!(plain[..], [LoopEvent::Guard { .. }]));

    let mut numbers = Numbers::default();
    Forward(&mut numbers).emit_numbered(LoopEvent::Guard { text: "g".into() }, 3);
    Forward(&mut numbers).emit(LoopEvent::Guard { text: "g".into() });
    assert_eq!(numbers.0, [Some(3), None]);
}

/// What `--json` writes, a Rust program reads back as the same event.
#[test]
fn every_event_reads_back_from_its_json_line() {
    let call = tool_answer(&[("c1", "Read", serde_json::json!({"path": "/a"}))]);
    let call = call.tool_calls().next().unwrap().clone();
    let events = [
        LoopEvent::User {
            message: UserMessage {
                content: "hi".into(),
                media: Vec::new(),
            },
        },
        LoopEvent::ModelStart {
            provider: "p".into(),
            model: "m".into(),
        },
        LoopEvent::TextDelta { text: "t".into() },
        LoopEvent::ThinkingDelta { text: "r".into() },
        LoopEvent::ToolCallStart {
            id: "c1".into(),
            name: "Read".into(),
        },
        LoopEvent::Assistant {
            message: text_answer("done"),
        },
        LoopEvent::ToolResult {
            call: call.clone(),
            message: ToolResultMessage {
                tool_call_id: call.id.clone(),
                tool_name: call.name.clone(),
                content: "content".into(),
                is_error: false,
                media: Vec::new(),
            },
            output: ToolOutput::text("content"),
            duration_ms: 3,
        },
        LoopEvent::Guard { text: "g".into() },
        LoopEvent::turn_end(TurnOutcome::new(StopReason::EndTurn), Usage::default(), 9),
        LoopEvent::turn_end(
            TurnOutcome::error(StopReason::MaxTokens, "40 model calls")
                .with_limit(Limit::TurnSteps(40)),
            Usage::default(),
            9,
        ),
        LoopEvent::turn_end(
            TurnOutcome {
                error_kind: Some(ErrorKind::RateLimited),
                ..TurnOutcome::error(StopReason::Error, "429")
            },
            Usage::default(),
            9,
        ),
        LoopEvent::turn_end(wound_down(Meter::ContextTokens), Usage::default(), 9),
    ];
    for ev in events {
        let line = serde_json::to_string(&ev).unwrap();
        let back: LoopEvent = serde_json::from_str(&line).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), line);
    }
}

/// A turn that answered after it was told to wind down on `meter`.
fn wound_down(meter: Meter) -> TurnOutcome {
    let mut end = TurnOutcome::new(StopReason::EndTurn);
    end.wound_down = Some(meter);
    end
}

/// A `turn_end` says which meter its turn wound down on, and reads it back.
#[test]
fn a_turn_end_says_which_meter_its_turn_wound_down_on() {
    let end = wound_down(Meter::Usd(crate::threshold::Scope::Turn));
    let ev = LoopEvent::turn_end(end.clone(), Usage::default(), 9);
    let line = serde_json::to_value(&ev).unwrap();
    assert_eq!(line["woundDown"], "turn_usd");
    let back: LoopEvent = serde_json::from_value(line).unwrap();
    assert_eq!(back.to_turn_outcome(), Some(end));
}

/// The end note is one line for the states a person must act on. A
/// declared complete and a plain end are quiet; an implicit end after the
/// policy's retries is the one warning without a declared status.
#[test]
fn an_end_note_only_needs_attention() {
    let mut end = TurnOutcome::new(StopReason::EndTurn);
    assert_eq!(end.end_note(), None);
    end.ended_without_end_turn = true;
    assert_eq!(
        end.end_note(),
        Some("Turn ended without a complete EndTurn call.")
    );

    for (status, note) in [
        (EndTurnStatus::Complete, None),
        (
            EndTurnStatus::Blocked,
            Some("Turn blocked: the agent cannot proceed."),
        ),
        (
            EndTurnStatus::NeedsInput,
            Some("Turn needs input: the agent is waiting on you."),
        ),
    ] {
        let mut end = TurnOutcome::new(StopReason::EndTurn);
        end.end_status = Some(status);
        assert_eq!(end.end_note(), note);
        assert_eq!(TurnOutcome::end_note_for(Some(status), false), note);
        // A declared status wins over the implicit-end flag.
        end.ended_without_end_turn = true;
        assert_eq!(end.end_note(), note);
        assert_eq!(TurnOutcome::end_note_for(Some(status), true), note);
    }
    assert_eq!(
        TurnOutcome::end_note_for(None, true),
        Some("Turn ended without a complete EndTurn call.")
    );
    assert_eq!(TurnOutcome::end_note_for(None, false), None);
}

#[test]
fn explicit_end_fields_survive_wire_round_trip() {
    let legacy = serde_json::to_value(LoopEvent::turn_end(
        TurnOutcome::new(StopReason::EndTurn),
        Usage::default(),
        9,
    ))
    .unwrap();
    for (key, value) in [
        ("endStatus", Value::from("needs_input")),
        ("endedWithoutEndTurn", Value::from(true)),
    ] {
        assert!(legacy.get(key).is_none());
        let mut frame = legacy.clone();
        frame[key] = value;
        let read: LoopEvent = serde_json::from_value(frame.clone()).unwrap();
        let rebuilt = LoopEvent::turn_end(read.to_turn_outcome().unwrap(), Usage::default(), 9);
        assert_eq!(serde_json::to_value(rebuilt).unwrap(), frame);
    }
}

/// `ev`'s JSON line, changed by `edit` as a newer haest might write it, read back.
fn read_edited(ev: LoopEvent, edit: impl FnOnce(&mut Value)) -> serde_json::Result<LoopEvent> {
    let mut line = serde_json::to_value(&ev).unwrap();
    edit(&mut line);
    serde_json::from_value(line)
}

/// A word a newer haest adds never loses an event: a stop reason this haest
/// does not know reads as `error` (never a clean finish), a limit set by a
/// setting it does not know as none (the turn's `error` still says it), a
/// meter it does not know as a wind-down (never as an answer), and a
/// media part of a kind it does not know is left out, the message kept. The
/// words on their own stay strict.
#[test]
fn a_word_a_newer_haest_adds_keeps_the_event() {
    let end = TurnOutcome {
        error_kind: Some(ErrorKind::RateLimited),
        ..TurnOutcome::error(StopReason::MaxTokens, "past the moon")
            .with_limit(Limit::TurnSteps(40))
    };
    let end = read_edited(LoopEvent::turn_end(end, Usage::default(), 9), |v| {
        v["stopReason"] = "paused".into();
        v["limit"] = serde_json::json!({"setting": "max_moons", "value": 1});
        v["errorKind"] = "moon_dust".into();
        v["woundDown"] = "moon_phase".into();
    });
    let end = end.as_ref().map(LoopEvent::to_turn_outcome);
    assert!(
        matches!(
            &end,
            Ok(Some(TurnOutcome { stop_reason: StopReason::Error, limit: None, error: Some(e), error_kind: Some(ErrorKind::Other), wound_down: Some(_), .. }))
                if e == "past the moon"
        ),
        "{end:?}"
    );

    let answer = LoopEvent::Assistant {
        message: text_answer("done"),
    };
    let answer = read_edited(answer, |v| v["message"]["stopReason"] = "paused".into());
    assert!(
        matches!(&answer, Ok(LoopEvent::Assistant { message })
            if message.stop_reason == StopReason::Error && message.text() == "done"),
        "{answer:?}"
    );

    let image = MediaPart {
        kind: MediaKind::Image,
        media_type: "image/png".into(),
        data: "AA==".into(),
        name: "a.png".into(),
    };
    let user = LoopEvent::User {
        message: UserMessage {
            content: "look".into(),
            media: vec![image.clone(), image.clone()],
        },
    };
    let user = read_edited(user, |v| {
        v["message"]["media"][1]["kind"] = "hologram".into()
    });
    assert!(
        matches!(&user, Ok(LoopEvent::User { message })
            if message.content == "look" && message.media == [image.clone()]),
        "{user:?}"
    );

    let call = tool_answer(&[("c1", "Look", serde_json::json!({}))]);
    let call = call.tool_calls().next().unwrap().clone();
    let result = LoopEvent::ToolResult {
        call: call.clone(),
        message: ToolResultMessage {
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            content: "seen".into(),
            is_error: false,
            media: vec![image.clone(), image.clone()],
        },
        output: ToolOutput {
            media: vec![image.clone(), image.clone()],
            ..ToolOutput::text("seen")
        },
        duration_ms: 3,
    };
    let result = read_edited(result, |v| {
        v["message"]["media"][0]["kind"] = "hologram".into();
        v["output"]["media"][1]["kind"] = "hologram".into();
    });
    assert!(
        matches!(&result, Ok(LoopEvent::ToolResult { message, output, .. })
            if message.media == [image.clone()] && output.media == [image.clone()]),
        "{result:?}"
    );

    // A part with no kind at all, or a kind that is no word, is no newer
    // haest's: still refused.
    let user = || LoopEvent::User {
        message: UserMessage {
            content: "look".into(),
            media: vec![image.clone()],
        },
    };
    let missing = read_edited(user(), |v| {
        v["message"]["media"][0]
            .as_object_mut()
            .unwrap()
            .remove("kind");
    });
    assert!(missing.is_err(), "{missing:?}");
    let number = read_edited(user(), |v| v["message"]["media"][0]["kind"] = 7.into());
    assert!(number.is_err(), "{number:?}");

    assert!(serde_json::from_str::<StopReason>(r#""paused""#).is_err());
    assert!(serde_json::from_str::<MediaKind>(r#""hologram""#).is_err());
    assert!(serde_json::from_str::<Limit>(r#"{"setting":"max_moons","value":1}"#).is_err());
}

/// A host reads a call's view by these keys: renaming one is a wire change.
#[test]
fn a_call_shown_is_a_json_line_of_id_kind_and_canonical() {
    let shown = LoopEvent::ToolCallShown {
        id: "c1".into(),
        kind: "shell.exec".into(),
        canonical: serde_json::from_value(serde_json::json!({"command": "ls"})).unwrap(),
    };
    assert_eq!(
        serde_json::to_string(&shown).unwrap(),
        r#"{"type":"tool_call_shown","id":"c1","kind":"shell.exec","canonical":{"command":"ls"}}"#
    );
    let back: LoopEvent = serde_json::from_str(&serde_json::to_string(&shown).unwrap()).unwrap();
    assert!(matches!(back, LoopEvent::ToolCallShown { id, .. } if id == "c1"));
}
