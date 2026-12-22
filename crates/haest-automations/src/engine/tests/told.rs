//! Silence, and what the program tells of itself.

use super::*;

fn quiet(more: &str) -> String {
    format!(
        "name: x\non:\n  command: {{ run: tail -f log{more} }}\n  quiet: 5m\nsteps:\n  - run: a\n"
    )
}

#[test]
fn quiet_comes_once_until_something_is_heard() {
    let mut world = World::new(&[&quiet("")]);
    world.pass(5 * MINUTE - SECOND);
    assert!(world.going().is_empty());
    world.pass(SECOND);
    assert_eq!(world.steps.len(), 1);
    let event = &input(&world.steps[0].1)["event"];
    assert_eq!(event["trigger"], "quiet");
    assert_eq!(event["seconds"], 300);
    world.end(true);
    world.pass(HOUR);
    assert!(world.steps.is_empty(), "still the same silence");

    world.line("here again");
    world.end(true);
    world.pass(4 * MINUTE);
    world.line("and again");
    world.end(true);
    world.pass(5 * MINUTE - SECOND);
    assert!(world.steps.is_empty(), "each line puts it off");
    world.pass(SECOND);
    assert_eq!(world.steps.len(), 1);
}

/// A line the rule does not run for is no silence.
#[test]
fn a_line_nobody_asked_for_ends_the_quiet_too() {
    let mut world = World::new(&[&quiet(", types: [end]")]);
    world.pass(4 * MINUTE);
    world.line("working");
    world.pass(4 * MINUTE);
    assert!(world.steps.is_empty());
    world.pass(MINUTE);
    assert_eq!(world.steps.len(), 1);
}

#[test]
fn sleep_and_a_pause_are_no_quiet() {
    let mut world = World::new(&[&quiet("")]);
    world.now += 8 * HOUR;
    let effects = world.engine.tick(world.now);
    world.take(effects);
    assert!(world.steps.is_empty(), "the command slept too");
    world.pass(5 * MINUTE);
    assert_eq!(world.steps.len(), 1);
    world.end(true);

    world.line("on");
    world.end(true);
    let effects = world.engine.pause(world.now, "x");
    world.take(effects);
    world.pass(HOUR);
    assert!(world.steps.is_empty(), "nobody listened");
    let effects = world.engine.resume(world.now, "x");
    world.take(effects);
    world.pass(4 * MINUTE);
    assert!(world.steps.is_empty(), "it listens anew");
    world.pass(MINUTE);
    assert_eq!(world.steps.len(), 1);
}

/// What a program with orders of its own tells.
#[test]
fn a_rule_hears_the_programs_own_events_of_the_types_it_names() {
    let rule =
        "name: x\non:\n  order: { types: paid }\nif: event.total > 10\nsteps:\n  - run: ship\n";
    let mut world = World::new(&[rule]);
    let tell = |world: &mut World, kind: &str, data: Value, chain: &[&str]| {
        let chain = chain.iter().map(ToString::to_string).collect();
        let Value::Object(data) = data else {
            panic!("a map")
        };
        let effects = world.engine.emit(world.now, "order", kind, data, chain);
        world.take(effects);
    };
    tell(&mut world, "sent", json!({"total": 50}), &[]);
    assert!(world.log("x").is_empty(), "not a type it named");
    tell(&mut world, "paid", json!({"total": 5}), &[]);
    assert_eq!(world.last("x"), What::NoMatch { condition: 1 });
    tell(
        &mut world,
        "paid",
        json!({"total": 50, "card": "4111"}),
        &["x"],
    );
    assert_eq!(world.last("x"), What::Cycle, "its own run led to it");

    tell(
        &mut world,
        "paid",
        json!({"total": 50, "card": "4111"}),
        &[],
    );
    let event = &input(&world.steps[0].1)["event"];
    assert_eq!(event["total"], 50);
    assert_eq!(event["type"], "paid");
    assert_eq!(event.get("card"), None, "nobody said it has one");
    world.end(true);
    tell(&mut world, "paid", json!({}), &[]);
    assert!(
        matches!(
            world.last("x"),
            What::NoMatch { .. } | What::ConditionFailed { .. }
        ),
        "a field left out is null: {:?}",
        world.last("x")
    );
}
