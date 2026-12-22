use super::*;

fn dispatched(name: &str, rest: &str) -> String {
    format!("name: {name}\non:\n  repository_dispatch:\n{rest}\nsteps:\n  - run: {name}\n")
}

/// Debounce: a burst is one run, with the last of it.
#[test]
fn events_that_come_close_together_become_one() {
    let mut world = World::new(&[&dispatched("x", "  settle: 2s\n  settle-max: 5s")]);
    world.send("a");
    world.pass(SECOND);
    world.send("b");
    world.pass(SECOND);
    assert!(world.steps.is_empty());
    world.pass(SECOND);
    let event = &input(&world.steps[0].1)["event"];
    assert_eq!((&event["type"], &event["count"]), (&json!("b"), &json!(2)));
    world.end(true);
    // One that never ends does not put it off for ever.
    for _ in 0..5 {
        world.send("c");
        world.pass(SECOND);
    }
    assert_eq!(world.steps.len(), 1);
}

#[test]
fn what_settles_in_the_cooldown_waits_for_its_end() {
    let mut world = World::new(&[&dispatched("x", "  settle: 1s\n  cooldown: 1m")]);
    world.send("a");
    world.pass(SECOND);
    world.end(true);
    world.send("b");
    world.pass(30 * SECOND);
    assert!(world.steps.is_empty());
    world.pass(30 * SECOND);
    assert_eq!(world.steps.len(), 1);
}

#[test]
fn a_rule_fires_no_more_often_in_an_hour_than_its_cap() {
    let mut world = World::new(&[&dispatched("x", "max-per-hour: 3")]);
    for _ in 0..5 {
        world.send("a");
        if !world.steps.is_empty() {
            world.end(true);
        }
        world.pass(MINUTE);
    }
    assert_eq!(world.engine.status("x").unwrap().runs, 3);
    assert_eq!(world.last("x"), What::Capped);
    world.pass(55 * MINUTE);
    world.send("a");
    assert_eq!(world.engine.status("x").unwrap().runs, 4);
}

#[test]
fn rules_of_one_group_take_turns() {
    let group = "concurrency: cargo";
    let mut world = World::new(&[&dispatched("a", group), &dispatched("b", group)]);
    world.send("go");
    assert_eq!(world.going(), ["a"]);
    world.end(true);
    assert_eq!(world.going(), ["b"]);
    let mut world = World::new(&[&dispatched("a", ""), &dispatched("b", "")]);
    world.send("go");
    assert_eq!(world.going(), ["a", "b"]);
}

#[test]
fn a_newer_run_takes_the_place_of_the_one_going() {
    let mut world = World::new(&[&dispatched(
        "x",
        "concurrency: { cancel-in-progress: true }",
    )]);
    world.send("one");
    world.send("two");
    let (first, _) = world.steps[0].clone();
    assert_eq!(world.cancelled, std::slice::from_ref(&first));
    assert_eq!(world.steps.len(), 1, "it starts when the first is gone");
    world.end_step(&first, false);
    assert_eq!(world.conclusions("x"), [Outcome::Cancelled]);
    assert_eq!(input(&world.steps[0].1)["event"]["type"], "two");
}

#[test]
fn a_queue_loses_none_and_has_an_end() {
    let mut world = World::new(&[&dispatched(
        "x",
        "concurrency: { queue: max }\nmax-per-hour: 500",
    )]);
    for n in 0..102 {
        world.send(&n.to_string());
    }
    assert_eq!(world.last("x"), What::Full);
    for n in 0..101 {
        assert_eq!(input(&world.steps[0].1)["event"]["type"], n.to_string());
        world.end(true);
    }
    assert!(world.steps.is_empty());
}

#[test]
fn a_rule_ends_when_it_says_but_not_in_the_middle_of_a_run() {
    let mut world = World::new(&[&dispatched("x", "  stop-after: +7d")]);
    world.pass(7 * 24 * HOUR - MINUTE);
    world.send("a");
    world.pass(MINUTE);
    assert!(world.over.is_empty());
    world.end(true);
    assert_eq!(world.over, [("x".to_string(), Over::StopAfter)]);
}

#[test]
fn a_paused_rule_hears_nothing_and_finishes_what_it_began() {
    let mut world = World::new(&[&dispatched("x", "")]);
    world.send("a");
    let effects = world.engine.pause(world.now, "x");
    world.take(effects);
    world.send("b");
    assert_eq!(world.last("x"), What::Paused);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
    assert!(world.steps.is_empty());
    let effects = world.engine.resume(world.now, "x");
    world.take(effects);
    world.send("c");
    assert_eq!(world.steps.len(), 1);
}

/// `max-chain` counts them.
#[test]
fn events_made_one_were_led_to_by_as_many_runs_as_the_longer_chain_of_them() {
    let chain = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let event = |names| state::Event {
        chain: chain(names),
        ..Default::default()
    };
    let mut one = event(&["a", "a", "b"]);
    one.merge(event(&["a", "c"]));
    one.chain.sort();
    assert_eq!(one.chain, chain(&["a", "a", "b", "c"]));
}

/// What somebody asked for is its own run, with its own inputs.
#[test]
fn a_run_by_hand_is_made_one_with_no_other() {
    let yaml = "name: x\non:\n  workflow_dispatch: { inputs: { env: { default: dev } } }\n  repository_dispatch:\nsteps:\n  - run: a\n";
    let mut world = World::new(&[yaml]);
    world.send("1");
    let inputs = json!({ "env": "prod" });
    let effects = (world.engine).run(world.now, "x", inputs.as_object().unwrap());
    world.take(effects.unwrap());
    world.send("2");
    world.end(true);
    assert_eq!(input(&world.steps[0].1)["inputs"]["env"], "prod");
    world.end(true);
    assert_eq!(input(&world.steps[0].1)["event"]["type"], "2");
}

#[test]
fn a_rule_past_its_end_begins_nothing_more() {
    let yaml = dispatched("x", "  stop-after: +1h\nconcurrency: { queue: max }");
    let mut world = World::new(&[&yaml]);
    world.send("1");
    world.send("2");
    world.pass(2 * HOUR);
    world.send("late");
    assert_eq!(world.last("x"), What::Stopped);
    world.end(true);
    assert!(world.steps.is_empty());
    assert_eq!(world.over, [("x".to_string(), Over::StopAfter)]);
}

#[test]
fn a_paused_rule_begins_only_what_a_hand_asks() {
    let yaml = dispatched("x", "  workflow_dispatch:\nconcurrency: { queue: max }");
    let mut world = World::new(&[&yaml]);
    world.send("1");
    world.send("2");
    let effects = world.engine.pause(world.now, "x");
    world.take(effects);
    world.end(true);
    assert!(world.steps.is_empty());
    let effects = world.engine.run(world.now, "x", &Map::new());
    world.take(effects.unwrap());
    assert_eq!(
        input(&world.steps[0].1)["event"]["trigger"],
        "workflow_dispatch"
    );
    world.end(true);
    let effects = world.engine.resume(world.now, "x");
    world.take(effects);
    assert_eq!(input(&world.steps[0].1)["event"]["type"], "2", "it waited");
}
