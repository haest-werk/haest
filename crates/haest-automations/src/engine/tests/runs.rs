use super::*;

/// A world with one run of `steps` begun.
fn run(steps: &str) -> World {
    let yaml = format!("name: x\non: repository_dispatch\nsteps:\n{steps}");
    let mut world = World::new(&[&yaml]);
    world.send("go");
    world
}

#[test]
fn the_first_failure_ends_the_job_but_for_the_steps_that_ask_for_it() {
    let mut world = run(
        "  - run: a\n  - run: b\n  - run: c\n    if: event.count == 1\n  - run: d\n    if: failure()\n  - run: e\n    if: always()\n",
    );
    world.end(false);
    assert_eq!(world.going(), ["d"]);
    world.end(true);
    assert_eq!(world.going(), ["e"]);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
}

#[test]
fn a_step_that_may_fail_leaves_its_outcome_to_the_next() {
    let mut world = run(
        "  - id: t\n    run: a\n    continue-on-error: true\n  - run: b\n    if: steps.t.outcome == 'failure' && steps.t.conclusion == 'success'\n",
    );
    world.end(false);
    assert_eq!(world.going(), ["b"]);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
}

#[test]
fn a_later_step_gets_what_an_earlier_one_gave() {
    let mut world = run(
        "  - id: a\n    run: a\n  - uses: note\n    with: { text: '${{ steps.a.outputs.json.n }}' }\n",
    );
    let (step, _) = world.steps.remove(0);
    let mut outputs = Map::new();
    outputs.insert("json".into(), json!({ "n": 7 }));
    outputs.insert("stdout".into(), "é".repeat(100_000).into());
    let effects = world.engine.step_ended(T0, &step, StepEnd::ok(outputs));
    world.take(effects);
    let Work::Uses { with, .. } = &world.steps[0].1.0 else {
        panic!("a note")
    };
    assert_eq!(with["text"], 7);
    let kept = serde_json::to_string(&world.saved["x"]).unwrap();
    assert!(kept.len() < 70_000, "a long text is cut: {}", kept.len());
}

#[test]
fn steps_side_by_side_are_waited_for_together() {
    let mut world = run("  - parallel:\n      - run: a\n      - run: b\n  - run: c\n");
    assert_eq!(world.going(), ["a", "b"]);
    world.end(true);
    assert_eq!(world.going(), ["b"]);
    world.end(true);
    assert_eq!(world.going(), ["c"]);

    let mut world = run("  - parallel:\n      - run: a\n      - run: b\n  - run: c\n");
    world.end(false);
    world.end(true);
    assert!(world.steps.is_empty(), "one of them failed");
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
}

#[test]
fn a_background_step_nobody_waits_for_still_counts() {
    let mut world = run("  - run: a\n    background: true\n  - run: b\n");
    assert_eq!(world.going(), ["a", "b"]);
    let b = world.steps[1].0.clone();
    world.end_step(&b, true);
    assert!(
        world.conclusions("x").is_empty(),
        "the job waits at its end"
    );
    world.end(false);
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
}

#[test]
fn a_cancelled_step_is_no_failure() {
    let mut world = run(
        "  - id: server\n    run: serve\n    background: true\n  - run: test\n  - cancel: server\n",
    );
    let test = world.steps[1].0.clone();
    world.end_step(&test, true);
    let serve = world.steps[0].0.clone();
    assert_eq!(world.cancelled, std::slice::from_ref(&serve));
    world.end_step(&serve, false);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
}

#[test]
fn ten_run_in_the_background_at_most() {
    let steps: String = (0..12).map(|n| format!("      - run: s{n}\n")).collect();
    let mut world = run(&format!("  - parallel:\n{steps}"));
    assert_eq!(world.steps.len(), 10);
    world.end(true);
    assert_eq!(world.steps.len(), 10);
    while !world.steps.is_empty() {
        world.end(true);
    }
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
}

#[test]
fn a_step_that_takes_too_long_is_stopped_and_failed() {
    let mut world = run("  - run: a\n    timeout-minutes: 5\n  - run: b\n    if: failure()\n");
    let (slow, _) = world.steps[0].clone();
    world.pass(5 * MINUTE);
    assert_eq!(world.cancelled, std::slice::from_ref(&slow));
    assert_eq!(world.steps.len(), 2, "the next goes on without it");
    let effects = world
        .engine
        .step_ended(world.now, &slow, StepEnd::ok(Map::new()));
    assert!(effects.is_empty(), "its end comes too late: {effects:?}");
}

#[test]
fn a_stopped_run_does_its_last_rites_only() {
    let mut world = run("  - run: a\n  - run: b\n  - run: clean\n    if: cancelled()\n");
    let effects = world.engine.cancel(world.now, "x", None);
    world.take(effects);
    world.end(false);
    assert_eq!(world.going(), ["clean"]);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Cancelled]);
}

#[test]
fn a_condition_of_a_step_that_cannot_be_read_fails_it() {
    let mut world = run("  - run: a\n    if: event.client_payload.nope\n  - run: b\n");
    assert!(world.steps.is_empty());
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
    world.send("go");
    world.send("go");
    assert_eq!(world.notices, [Notice::RunsFail]);
}

/// Only what a step says it needs is handed to it, as text.
#[test]
fn the_environment_is_filled_in_for_a_command() {
    let world = run("  - run: echo $N $T\n    env: { N: '${{ event.count }}', T: 'a b' }\n");
    let Work::Run { env, script, .. } = &world.steps[0].1.0 else {
        panic!("a command")
    };
    assert_eq!(script.run, "echo $N $T");
    let env: Vec<_> = env.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    assert_eq!(env, [("N", "1"), ("T", "a b")]);
}

/// A run that a step ends with `with`, and then a cleanup.
fn leave(with: &str) -> World {
    let mut world = run(&format!(
        "  - id: a\n    run: a\n  - uses: exit\n    if: steps.a.outcome == 'success'\n    with: {with}\n  - run: b\n  - run: c\n    if: success()\n  - run: broke\n    if: failure()\n  - run: clean\n    if: always()\n"
    ));
    world.end(true);
    world
}

#[test]
fn a_step_ends_the_run_early_and_well() {
    let mut world = leave("{ message: merged already }");
    assert_eq!(world.going(), ["clean"]);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
    assert!(world.notices.is_empty());
    let left = What::Left {
        run: 1,
        status: ExitStatus::Success,
        message: Some("merged already".into()),
    };
    assert!(world.log("x").contains(&(left, 1)));
}

#[test]
fn an_early_end_can_warn_or_fail() {
    let mut world = leave("{ status: warning, message: 12 }");
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
    let message = Some("12".into());
    assert_eq!(world.notices, [Notice::Warned { message }]);

    let mut world = leave("{ status: failure }");
    assert_eq!(world.going(), ["broke"]);
    world.end(true);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
}

#[test]
fn a_status_that_turns_out_to_be_none_fails_the_run() {
    let mut world = leave("{ status: '${{ steps.a.outcome + \"!\" }}' }");
    assert_eq!(world.going(), ["broke"]);
    world.end(true);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);
}

#[test]
fn an_early_end_stops_what_runs_beside_it() {
    let mut world = run(
        "  - id: server\n    run: serve\n    background: true\n  - uses: exit\n  - run: test\n  - wait: server\n",
    );
    let serve = world.steps[0].0.clone();
    assert_eq!(world.cancelled, std::slice::from_ref(&serve));
    assert!(world.conclusions("x").is_empty(), "it is not gone yet");
    let saved = world.saved.clone();
    world.end_step(&serve, false);
    assert!(world.steps.is_empty());
    assert_eq!(world.conclusions("x"), [Outcome::Success]);

    world.saved = saved;
    world.crash();
    assert!(world.steps.is_empty(), "nor does a restart go on with it");
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
}
