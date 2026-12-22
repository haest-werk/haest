use super::*;

fn scheduled(on: &str) -> String {
    format!("name: x\non:\n  schedule: {on}\nsteps:\n  - run: a\n")
}

#[test]
fn a_time_missed_while_the_machine_slept_is_run_once_late() {
    let mut world = World::new(&[&scheduled("{ every: 10m }")]);
    world.now += 65 * MINUTE;
    let effects = world.engine.tick(world.now);
    world.take(effects);
    assert_eq!(world.steps.len(), 1);
    assert_eq!(input(&world.steps[0].1)["event"]["missed"], 5);
    assert_eq!(
        world.engine.next_deadline(),
        Some(T0 + 70 * MINUTE),
        "the pace is kept"
    );
}

#[test]
fn a_cron_time_is_read_on_its_own_zones_clock() {
    let yaml = scheduled("{ cron: '0 9 * * *', timezone: Asia/Tokyo }");
    let world = World::new(&[&yaml]);
    assert_eq!(world.engine.next_deadline(), Some(T0 + 16 * HOUR));
}

#[test]
fn one_point_in_time_comes_once_and_the_rule_is_over() {
    let mut world = World::new(&[&scheduled("{ at: 2027-01-15T09:00:00Z }")]);
    world.pass(HOUR);
    assert_eq!(world.going(), ["a"]);
    assert!(world.over.is_empty(), "its run goes on");
    world.end(true);
    assert_eq!(world.over, [("x".to_string(), Over::NothingLeft)]);
    assert_eq!(world.engine.rules().count(), 0);
}

const LINES: &str = "\
name: x
on:
  command: { run: tail -f log }
if: event.line.contains('ERROR')
steps:
  - run: look
";

#[test]
fn a_commands_lines_are_events() {
    let mut world = World::new(&[LINES]);
    world.line("fine");
    assert_eq!(world.last("x"), What::NoMatch { condition: 1 });
    world.line("ERROR 1");
    assert_eq!(world.going(), ["look"]);
    world.line("ERROR 2");
    assert_eq!(world.last("x"), What::Queued);
    world.line("ERROR 3");
    assert_eq!(world.last("x"), What::Merged);
    world.end(true);
    let event = &input(&world.steps[0].1)["event"];
    assert_eq!(
        (&event["line"], &event["count"]),
        (&json!("ERROR 3"), &json!(2))
    );
    assert_eq!(event["earlier"][0]["line"], "ERROR 2", "none is lost");
}

#[test]
fn a_command_that_fails_is_started_again_and_one_that_is_done_is_not() {
    let mut world = World::new(&[LINES]);
    for _ in 0..3 {
        let source = world.listening.pop().unwrap();
        let effects = world.engine.ended(world.now, &source, Some(1));
        world.take(effects);
        world.pass(999);
        assert!(
            world.listening.is_empty(),
            "after a pause of a second or more"
        );
        world.pass(MINUTE);
        assert_eq!(world.listening.len(), 1);
        let late = world.engine.heard(world.now, &source, "ERROR");
        assert!(late.is_empty(), "a line of the one before");
    }
    assert!(matches!(world.notices[..], [Notice::SourceFails { .. }]));
    let source = world.listening.pop().unwrap();
    let effects = world.engine.ended(world.now, &source, Some(0));
    world.take(effects);
    assert_eq!(world.over, [("x".to_string(), Over::NothingLeft)]);
}

#[test]
fn a_jobs_end_is_an_event_when_the_rule_asks() {
    let yaml = "name: x\non:\n  job: { id: b1, types: end }\nif: event.exit_code != 0\nsteps:\n  - run: a\n";
    let mut world = World::new(&[yaml]);
    world.line("a line it did not ask for");
    assert!(world.log("x").is_empty());
    let source = world.listening.pop().unwrap();
    let effects = world.engine.ended(world.now, &source, Some(101));
    world.take(effects);
    assert_eq!(world.going(), ["a"]);
}

const HAND: &str = "\
name: x
on:
  workflow_dispatch:
    inputs:
      n: { type: number, required: true }
      dry: { type: boolean, default: true }
if: 'false'
steps:
  - run: a
";

#[test]
fn a_run_by_hand_takes_its_inputs_and_asks_no_condition() {
    let mut engine = Engine::new();
    engine.add(T0, rule(HAND));
    let mut run = |inputs: Value| engine.run(T0, "x", inputs.as_object().unwrap());
    assert!(matches!(run(json!({})), Err(RunError::MissingInput { .. })));
    assert!(matches!(
        run(json!({ "n": "many" })),
        Err(RunError::WrongInput { .. })
    ));
    assert!(matches!(
        run(json!({ "n": 1, "m": 1 })),
        Err(RunError::UnknownInput { .. })
    ));
    let effects = run(json!({ "n": "4" })).unwrap();
    let Some(Effect::Start { input, .. }) = effects.last() else {
        panic!("{effects:?}")
    };
    assert_eq!(input["inputs"], json!({ "n": 4, "dry": true }));
    assert!(matches!(
        engine.run(T0, "y", &Map::new()),
        Err(RunError::NoRule { .. })
    ));
}

fn sends(name: &str, hears: &str, sends: &str) -> String {
    format!(
        "name: {name}\non:\n  repository_dispatch: {{ types: {hears} }}\nsteps:\n  - uses: dispatch\n    with: {{ event-type: {sends} }}\n"
    )
}

/// E6.
#[test]
fn rules_that_wake_each_other_stop_at_the_first_round() {
    let (a, b) = (sends("a", "go", "went"), sends("b", "went", "go"));
    let mut world = World::new(&[&a, &b]);
    world.send("go");
    assert_eq!(world.last("a"), What::Cycle);
    assert_eq!(world.engine.status("a").unwrap().runs, 1);
    assert_eq!(world.engine.status("b").unwrap().runs, 1);

    // E3: a loop somebody asked for goes as far as it says.
    let (a, b) = (format!("{a}max-chain: 4\n"), format!("{b}max-chain: 9\n"));
    let mut world = World::new(&[&a, &b]);
    world.send("go");
    assert_eq!(world.engine.status("a").unwrap().runs, 4);
}

#[test]
fn a_rule_hears_how_another_ended() {
    let ci = "name: ci\non: repository_dispatch\nsteps:\n  - run: test\n";
    let after = "name: after\non:\n  workflow_run: { workflows: ci }\nif: event.conclusion == 'failure'\nsteps:\n  - run: fix\n";
    let mut world = World::new(&[ci, after]);
    world.send("go");
    world.end(true);
    assert_eq!(world.last("after"), What::NoMatch { condition: 1 });
    world.send("go");
    world.end(false);
    assert_eq!(world.going(), ["fix"]);
}
