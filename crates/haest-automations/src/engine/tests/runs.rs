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

const THREE: &str = "\
name: x
on: repository_dispatch
steps:
  - id: a
    run: a
  - run: b
    env: { A: '${{ steps.a.outputs.n }}', WHY: '${{ event.type }}' }
  - run: c
    if: failure()
";

/// `rerun`: from the step that failed, with what the ones before it gave.
#[test]
fn a_failed_run_goes_on_where_it_failed() {
    let mut world = World::new(&[THREE]);
    assert!(world.rerun(Rerun::Failed).is_err(), "nothing ran yet");
    world.send("why");
    let gave = || StepEnd::ok(Map::from_iter([("n".into(), json!(7))]));
    world.end_with(gave());
    world.end(false);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Failure]);

    world.crash();
    world.rerun(Rerun::Failed).unwrap();
    assert_eq!(world.going(), ["b"]);
    let Work::Run { env, .. } = &world.steps[0].1.0 else {
        panic!("a command")
    };
    let env: Vec<_> = env.iter().map(|(_, value)| value.as_str()).collect();
    assert_eq!(env, ["7", "why"]);
    assert!(world.rerun(Rerun::Failed).is_err(), "it goes already");
    world.end(false);
    assert_eq!(world.going(), ["c"], "a step for a failure runs again too");
    world.end(true);

    world.rerun(Rerun::All).unwrap();
    assert_eq!(world.going(), ["a"]);
    world.end_with(gave());
    world.end(true);
    assert!(world.rerun(Rerun::Failed).is_err(), "it went well");
}

/// The steps before it are those of another rule now.
#[test]
fn a_run_of_another_version_is_not_done_again() {
    let mut world = World::new(&[THREE]);
    world.send("why");
    world.end(false);
    world.end(true);
    let changed = world
        .engine
        .add(world.now, rule(&THREE.replace("run: b", "run: d")));
    world.take(changed);
    assert!(world.rerun(Rerun::Failed).is_err());
}

/// Nor does a new version take the old one's steps for its own.
#[test]
fn a_rerun_that_waits_begins_a_new_version_at_its_first_step() {
    let mut world = World::new(&[THREE]);
    world.send("why");
    world.end_with(StepEnd::ok(Map::from_iter([("n".into(), json!(7))])));
    world.end(false);
    world.end(true);
    world.send("beside");
    world.rerun(Rerun::Failed).unwrap();
    let changed = world
        .engine
        .add(world.now, rule(&THREE.replace("run: a", "run: z")));
    world.take(changed);
    world.end(false);
    world.end(true);
    assert_eq!(world.going(), ["z"]);
}

/// What a stop kept from running is left to do, and what an `if` did is not.
#[test]
fn a_run_stopped_between_two_steps_goes_on_after_the_one_it_did() {
    let yaml = "name: x\non: repository_dispatch\nsteps:\n  - run: a\n    if: false\n  - run: b\n  - run: c\n  - run: d\n    if: always()\n";
    let mut world = World::new(&[yaml]);
    world.send("go");
    assert_eq!(world.going(), ["b"]);
    let effects = world.engine.cancel(world.now, "x", None);
    world.take(effects);
    world.end(true);
    assert_eq!(world.going(), ["d"], "b was done before it heard");
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Cancelled]);
    world.crash();
    world.rerun(Rerun::Failed).unwrap();
    assert_eq!(world.going(), ["c"]);
}

/// An `exit` that went well still keeps the steps after it from running.
#[test]
fn a_rerun_keeps_to_an_exit() {
    let yaml = "name: x\non: repository_dispatch\nsteps:\n  - uses: exit\n  - run: a\n    if: always()\n  - run: b\n";
    let mut world = World::new(&[yaml]);
    world.send("go");
    world.end(false);
    world.rerun(Rerun::Failed).unwrap();
    assert_eq!(world.going(), ["a"]);
    world.end(true);
    assert!(world.steps.is_empty(), "{:?}", world.going());
    assert_eq!(world.conclusions("x"), [Outcome::Failure, Outcome::Success]);
}

/// `max-daily-usd`.
#[test]
fn a_rule_that_cost_enough_today_begins_no_more_dear_steps() {
    let dear = "name: x\non: repository_dispatch\nsteps:\n  - uses: dear\n    with: { max-daily-usd: 0.5 }\n";
    let mut world = World::new(&[dear]);
    for (cost, ends) in [
        (0.3, Outcome::Success),
        (0.3, Outcome::Success),
        (0.0, Outcome::Failure),
    ] {
        world.send("go");
        let effects = world.engine.spent(world.now, "x", cost);
        world.take(effects);
        if ends == Outcome::Success {
            let Work::Uses { with, .. } = &world.steps[0].1.0 else {
                panic!("a step of the program's")
            };
            assert!(with.is_empty(), "the engine keeps to it: {with:?}");
            world.end(true);
        }
        assert_eq!(world.conclusions("x").last(), Some(&ends));
        world.crash();
    }
    world.pass(24 * HOUR);
    world.send("go");
    assert_eq!(world.going(), ["dear"], "another day");
}

/// Whatever the clock and the program say, what it cost is not forgotten.
#[test]
fn a_cost_outlives_a_wrong_clock_and_a_wrong_number() {
    let dear = "name: x\non: repository_dispatch\nsteps:\n  - uses: dear\n    with: { max-daily-usd: 0.5 }\n";
    let blocked = |world: &mut World| {
        world.send("go");
        world.steps.is_empty()
    };
    let mut world = World::new(&[dear]);
    for usd in [f64::INFINITY, f64::NAN, -1.0] {
        let effects = world.engine.spent(world.now, "x", usd);
        world.take(effects);
    }
    world.crash();
    let effects = world.engine.spent(world.now, "x", 0.6);
    world.take(effects);
    world.now -= 24 * HOUR;
    let effects = world.engine.spent(world.now, "x", 0.1);
    world.take(effects);
    assert!(blocked(&mut world));
    let effects = world.engine.tick(world.now);
    world.take(effects);
    assert!(blocked(&mut world), "it moved with the clock");
    world.pass(24 * HOUR);
    assert!(!blocked(&mut world), "another day");
}
