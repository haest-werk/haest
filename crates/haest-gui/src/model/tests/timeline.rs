//! The timeline: model call bars, tool call lanes and turns.

use super::*;

#[test]
fn a_model_call_bar_spans_model_start_to_assistant_and_carries_its_cache_split() {
    let mut s = session();
    s.apply(&frame(1, 1000, main_path(), user("go")));
    s.apply(&frame(2, 1100, main_path(), model_start()));
    s.apply(&frame(
        3,
        1600,
        main_path(),
        answer(vec![text("ok")], usage(100, 600, 300)),
    ));
    let turn = &s.timelines[MAIN].turns[0];
    assert_eq!(turn.start_ts, 1000);
    let c = &turn.calls[0];
    assert_eq!((c.start_ts, c.end_ts), (1100, Some(1600)));
    let split = CacheSplit::of(c.usage.as_ref().unwrap()).unwrap();
    assert!((split.served - 0.6).abs() < 1e-6);
    assert!((split.written - 0.3).abs() < 1e-6);
    assert!((split.uncached - 0.1).abs() < 1e-6);
    assert_eq!(CacheSplit::of(&Usage::default()), None);
}

#[test]
fn the_calls_of_one_batch_stack_one_lane_each_and_end_at_their_answers() {
    let mut s = session();
    let calls: Vec<_> = (0..3)
        .map(|i| call(&format!("c{i}"), "Read", json!({"path": i})))
        .collect();
    let parts = calls.iter().cloned().map(AssistantPart::ToolCall).collect();
    s.apply(&frame(1, 1000, main_path(), user("read three")));
    s.apply(&frame(2, 1010, main_path(), model_start()));
    s.apply(&frame(
        3,
        1200,
        main_path(),
        answer(parts, Usage::default()),
    ));
    let turn = &s.timelines[MAIN].turns[0];
    assert_eq!(turn.lanes(), 4);
    assert!(
        turn.tools
            .iter()
            .all(|t| t.batch == 0 && t.end_ts.is_none())
    );
    assert_eq!(
        turn.tools.iter().map(|t| t.lane).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    // Each answer: its batch started `duration` before it.
    s.apply(&frame(
        4,
        1500,
        main_path(),
        result(&calls[0], "a", false, 300),
    ));
    s.apply(&frame(
        5,
        1700,
        main_path(),
        result(&calls[1], "b", true, 500),
    ));
    let turn = &s.timelines[MAIN].turns[0];
    assert_eq!(
        (turn.tools[0].start_ts, turn.tools[0].end_ts),
        (1200, Some(1500))
    );
    assert_eq!(
        (turn.tools[1].start_ts, turn.tools[1].end_ts),
        (1200, Some(1700))
    );
    assert!(turn.tools[1].error);
    // The turn ends: what still ran ends with it.
    s.apply(&frame(6, 1800, main_path(), turn_end()));
    let turn = &s.timelines[MAIN].turns[0];
    assert_eq!(turn.tools[2].end_ts, Some(1800));
    assert_eq!(turn.end_ts, Some(1800));
    assert!(!s.timelines[MAIN].is_running());
}

/// A turn a cap stopped names the cap on its track, though it ends
/// `max_tokens` like a turn the model's own output limit cut; one the
/// model finished says nothing, and a running one says it runs.
#[test]
fn a_track_a_cap_stopped_names_the_cap_not_max_tokens() {
    let mut s = session();
    let steps = Limit::TurnSteps(3);
    feed(
        &mut s,
        vec![
            user("a"),
            stopped(steps),
            user("b"),
            cut_off(),
            user("c"),
            turn_end(),
            user("d"),
        ],
    );
    let endings: Vec<_> = s.timelines[MAIN].turns.iter().map(Turn::ending).collect();
    let (capped, cut) = (endings[0].clone().unwrap(), endings[1].clone().unwrap());
    assert_ne!(capped, cut);
    assert!(capped.contains(steps.setting()), "{endings:?}");
    assert!(cut.contains("max tokens"), "{endings:?}");
    assert_eq!(endings[2], None);
    assert!(endings[3].is_some(), "a running turn says so: {endings:?}");
}

/// The track shows an ending's head: a cap's label leaves the cap's
/// setting for the tooltip, in the label column it would not fit; an
/// ending without detail shows whole.
#[test]
fn a_track_shows_an_endings_head_and_keeps_the_cap_for_its_tooltip() {
    use crate::model::timeline::brief;
    let capped = Limit::TurnSteps(3).stop_label().unwrap();
    let head = brief(&capped);
    assert!(!head.is_empty() && capped.starts_with(head), "{head:?}");
    assert!(!head.contains(Limit::TurnSteps(3).setting()), "{head:?}");
    assert_eq!(brief("max tokens"), "max tokens");
}

#[test]
fn steering_input_does_not_open_a_second_turn() {
    let mut s = session();
    feed(
        &mut s,
        vec![
            user("a"),
            model_start(),
            user("also b"),
            turn_end(),
            user("c"),
        ],
    );
    let turns = &s.timelines[MAIN].turns;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1].number, 2);
    assert!(turns[1].end_ts.is_none());
}
