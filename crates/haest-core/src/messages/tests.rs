use super::*;
use serde_json::json;

#[test]
fn a_ts_session_message_round_trips() {
    let ts = json!({
        "role": "assistant",
        "content": [
            {"type": "thinking", "thinking": "hm", "signature": "sig"},
            {"type": "text", "text": "hi"},
            {"type": "tool_call", "id": "c1", "name": "Read", "input": {"path": "a.txt"}}
        ],
        "provider": "anthropic",
        "model": "claude-x",
        "usage": {"input": 1, "output": 2, "cacheRead": 3, "cacheWrite": 4, "reasoning": 0, "costUsd": 0.5},
        "stopReason": "tool_use"
    });
    let msg: Message = serde_json::from_value(ts.clone()).unwrap();
    let Message::Assistant(a) = &msg else {
        panic!("not assistant")
    };
    assert_eq!(a.tool_calls().count(), 1);
    assert_eq!(a.stop_reason, StopReason::ToolUse);
    assert_eq!(serde_json::to_value(&msg).unwrap(), ts);
}

#[test]
fn a_ts_user_turn_with_media_round_trips() {
    let ts = json!({
        "role": "user",
        "content": "see these",
        "media": [
            {"kind": "image", "mediaType": "image/png", "data": "AA==", "name": "a.png"},
            {"kind": "file", "mediaType": "application/pdf", "data": "AA==", "name": "b.pdf"},
            {"kind": "audio", "mediaType": "audio/wav", "data": "AA==", "name": "c.wav"},
            {"kind": "video", "mediaType": "video/mp4", "data": "AA==", "name": "d.mp4"}
        ]
    });
    let msg: Message = serde_json::from_value(ts.clone()).unwrap();
    let Message::User(u) = &msg else {
        panic!("not user")
    };
    let kinds: Vec<_> = u.media.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, MediaKind::ALL);
    assert_eq!(serde_json::to_value(&msg).unwrap(), ts);
}

/// A cost that is no real amount (a provider's NaN, a refund) made the sum a
/// NaN, or lowered it: the turn's USD cap read that sum.
#[test]
fn usage_adds_no_cost_that_is_negative_or_not_finite() {
    let mut u = Usage {
        cost_usd: Some(0.25),
        ..Default::default()
    };
    for bad in [f64::NAN, -1.0, f64::INFINITY, f64::NEG_INFINITY] {
        u += &Usage {
            input: 1,
            cost_usd: Some(bad),
            ..Default::default()
        };
    }
    assert_eq!((u.cost_usd, u.input), (Some(0.25), 4));
    let unpriced: Usage = [Some(f64::NAN), None]
        .map(|cost_usd| Usage {
            cost_usd,
            ..Default::default()
        })
        .iter()
        .sum();
    assert_eq!(unpriced.cost_usd, None);
}

/// Two real costs summed past the largest float made the sum `inf`, and a
/// usage whose own cost was a NaN stayed one whatever was added to it.
#[test]
fn a_cost_sum_stops_at_f64_max_and_a_bad_cost_on_the_left_is_no_price() {
    let cost = |c: f64| Usage {
        cost_usd: Some(c),
        ..Default::default()
    };
    let total: Usage = [cost(f64::MAX), cost(f64::MAX)].iter().sum();
    assert_eq!(total.cost_usd, Some(f64::MAX));
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        let mut left = cost(bad);
        left += &cost(1.0);
        assert_eq!(left.cost_usd, Some(1.0), "{bad} on the left");
    }
}

/// Token counts come from outside (a provider's usage, a session file): a
/// sum or a total past u64::MAX stops there instead of overflowing.
#[test]
fn usage_sums_and_totals_saturate_at_u64_max() {
    let max = Usage {
        input: u64::MAX,
        output: u64::MAX,
        cache_read: u64::MAX,
        cache_write: u64::MAX,
        reasoning: u64::MAX,
        cache_write_1h: u64::MAX,
        cost_usd: None,
        estimated: false,
    };
    let mut sum = max.clone();
    sum += &max;
    assert_eq!(sum, max);
    assert_eq!(max.context_tokens(), u64::MAX);
}

/// A session written before haest split hour-long cache writes out reads and
/// writes back byte for byte; a usage that has some carries them.
#[test]
fn a_usage_without_hour_long_writes_replays_byte_for_byte() {
    let old = r#"{"input":1,"output":2,"cacheRead":3,"cacheWrite":4,"reasoning":0,"costUsd":0.5}"#;
    let usage: Usage = serde_json::from_str(old).unwrap();
    assert_eq!(usage.cache_write_1h, 0);
    assert_eq!(serde_json::to_string(&usage).unwrap(), old);
    let new =
        r#"{"input":1,"output":2,"cacheRead":3,"cacheWrite":4,"reasoning":0,"cacheWrite1h":4}"#;
    let usage: Usage = serde_json::from_str(new).unwrap();
    assert_eq!(usage.cache_write_1h, 4);
    assert_eq!(serde_json::to_string(&usage).unwrap(), new);
}

/// A usage the provider counted reads and writes as it always did; one
/// haest estimated (a stream cut before its provider counted it) says so,
/// and so does any sum it is in.
#[test]
fn an_estimated_usage_says_so_and_a_counted_one_is_unchanged() {
    let counted = r#"{"input":1,"output":2,"cacheRead":0,"cacheWrite":0,"reasoning":0}"#;
    let usage: Usage = serde_json::from_str(counted).unwrap();
    assert!(!usage.estimated);
    assert_eq!(serde_json::to_string(&usage).unwrap(), counted);
    let estimated =
        r#"{"input":1,"output":2,"cacheRead":0,"cacheWrite":0,"reasoning":0,"estimated":true}"#;
    let cut: Usage = serde_json::from_str(estimated).unwrap();
    assert!(cut.estimated);
    assert_eq!(serde_json::to_string(&cut).unwrap(), estimated);
    let sum: Usage = [usage, cut].iter().sum();
    assert!(sum.estimated);
}

/// A failed call's kind is stored with its message, left out when there is
/// none, and a kind a newer haest wrote reads as `Other` (a session file
/// never fails to load for it).
#[test]
fn an_error_kind_round_trips_and_an_unknown_one_reads_as_other() {
    let mut m = AssistantMessage::start("p", "m");
    assert!(!serde_json::to_string(&m).unwrap().contains("errorKind"));
    m.stop_reason = StopReason::Error;
    m.error_message = Some("402 spent".into());
    m.error_kind = Some(ErrorKind::PaymentRequired);
    let text = serde_json::to_string(&m).unwrap();
    assert!(text.contains(r#""errorKind":"payment_required""#), "{text}");
    assert_eq!(serde_json::from_str::<AssistantMessage>(&text).unwrap(), m);
    let newer = text.replace("payment_required", "a_kind_from_the_future");
    let read = serde_json::from_str::<AssistantMessage>(&newer).unwrap();
    assert_eq!(read.error_kind, Some(ErrorKind::Other));
}

/// `text` marked `phase`.
fn phased(text: &str, phase: TextPhase) -> AssistantPart {
    AssistantPart::Text {
        text: text.into(),
        phase: Some(phase),
    }
}

/// A text's phase is stored with it and read back; a text with none writes
/// no `phase` key (a session from before phases replays byte for byte); a
/// phase a newer haest wrote reads as none, the answer kept.
#[test]
fn a_text_phase_round_trips_and_an_unknown_one_reads_as_none() {
    let mut m = AssistantMessage::start("p", "m");
    m.content = vec![
        phased("Looking.", TextPhase::Commentary),
        AssistantPart::text("plain"),
        phased("Done.", TextPhase::FinalAnswer),
    ];
    let json = serde_json::to_value(&m).unwrap();
    assert_eq!(
        json["content"],
        json!([
            {"type": "text", "text": "Looking.", "phase": "commentary"},
            {"type": "text", "text": "plain"},
            {"type": "text", "text": "Done.", "phase": "final_answer"},
        ])
    );
    assert_eq!(
        serde_json::from_value::<AssistantMessage>(json.clone()).unwrap(),
        m
    );
    let mut newer = json;
    newer["content"][0]["phase"] = json!("partial_answer");
    let read = serde_json::from_value::<AssistantMessage>(newer).unwrap();
    assert_eq!(read.content[0], AssistantPart::text("Looking."));
    assert_eq!(read.content[1..], m.content[1..]);
}

/// Only an answer that calls nothing and whose visible text is all marked
/// commentary is a bare progress note; whitespace-only text does not count,
/// and text without a phase never makes one.
#[test]
fn only_visible_commentary_without_a_call_is_commentary_only() {
    let answer = |parts: Vec<AssistantPart>| AssistantMessage {
        content: parts,
        ..AssistantMessage::start("p", "m")
    };
    let note = || phased("Checking the tests.", TextPhase::Commentary);
    let call = || {
        AssistantPart::ToolCall(ToolCall {
            id: "c1".into(),
            name: "Read".into(),
            input: serde_json::Map::new(),
        })
    };
    let thinking = AssistantPart::Thinking {
        thinking: "hm".into(),
        signature: None,
        redacted: None,
    };
    assert!(answer(vec![note()]).is_commentary_only());
    assert!(
        answer(vec![
            thinking,
            note(),
            phased(" \n", TextPhase::FinalAnswer)
        ])
        .is_commentary_only()
    );
    assert!(answer(vec![note(), AssistantPart::text("  ")]).is_commentary_only());
    assert!(!answer(vec![]).is_commentary_only());
    assert!(!answer(vec![phased("  ", TextPhase::Commentary)]).is_commentary_only());
    assert!(!answer(vec![note(), call()]).is_commentary_only());
    assert!(!answer(vec![note(), AssistantPart::text("Done.")]).is_commentary_only());
    assert!(!answer(vec![note(), phased("Done.", TextPhase::FinalAnswer)]).is_commentary_only());
    assert!(!answer(vec![AssistantPart::text("Done.")]).is_commentary_only());
}
