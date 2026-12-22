use serde_json::json;

use super::*;
use crate::{ConditionError, StepKind};

fn host() -> Host {
    Host::new()
        .step("notify", StepKind::new().needs("text"))
        .step("prompt", StepKind::new().needs("prompt").ends_job().costs())
        .data("session")
}

fn rule(yaml: &str) -> Rule {
    Rule::from_yaml(yaml, &host()).unwrap_or_else(|e| panic!("{e}\n{yaml}"))
}

/// A rule run by hand, of these steps.
fn with_steps(steps: &str) -> String {
    format!("name: x\non: workflow_dispatch\nsteps:\n{steps}")
}

/// What is wrong with `yaml`: each thing's line, place and kind.
fn wrong(yaml: &str) -> Vec<(usize, String, ProblemKind)> {
    match Rule::from_yaml(yaml, &host()) {
        Err(RuleError::Problems(problems)) => (problems.into_iter())
            .map(|p| (p.line.unwrap(), p.place, p.kind))
            .collect(),
        other => panic!("{other:?}\n{yaml}"),
    }
}

/// The one thing wrong with `yaml`.
fn one_wrong(yaml: &str) -> ProblemKind {
    let mut found = wrong(yaml);
    assert_eq!(found.len(), 1, "{found:?}\n{yaml}");
    found.remove(0).2
}

fn wrong_step(steps: &str) -> ProblemKind {
    one_wrong(&with_steps(steps))
}

/// The one thing wrong with a rule of this `on` and `if`.
fn wrong_on(on: &str) -> ProblemKind {
    one_wrong(&format!("name: x\n{on}\nsteps:\n  - run: a\n"))
}

const RED_CI: &str = "\
name: red-ci
on:
  poll:
    run: gh pr checks 412 --json name,bucket
    every: 1m               # not more often
    for: 2m
  cooldown: 15m
if: event.json.exists(c, c.bucket == 'fail')
steps:
  - uses: prompt
    with:
      prompt: CI is red on PR 412. Read the failing job and fix it.
";

#[test]
fn the_plans_own_example_loads() {
    let rule = rule(RED_CI);
    assert_eq!(rule.name(), "red-ci");
    let [Trigger::Poll(poll)] = rule.on.triggers.as_slice() else {
        panic!("{:?}", rule.on)
    };
    assert_eq!(poll.every.as_secs(), 60);
    assert_eq!((poll.fire, poll.hold.as_secs()), (Fire::Rise, 120));
    assert_eq!(rule.on.cooldown.as_secs(), 900);
    assert_eq!(rule.max_per_hour, Some(12), "it wakes a model");
    assert_eq!(rule.concurrency.group, "red-ci");
}

#[test]
fn a_rule_written_out_reads_back_as_itself() {
    let from_file = rule(RED_CI);
    assert_eq!(rule(from_file.to_yaml()), from_file);
    let json = json!({
        "name": "red-ci",
        "description": null,
        "on": {
            "poll": {
                "run": "gh pr checks 412 --json name,bucket", "every": "1m", "for": "2m",
            },
            "cooldown": "15m",
        },
        "if": "event.json.exists(c, c.bucket == 'fail')",
        "steps": [{ "uses": "prompt", "with": {
            "prompt": "CI is red on PR 412. Read the failing job and fix it.",
        }}],
    });
    let from_json = Rule::from_json(&json, &host()).unwrap();
    assert_eq!(rule(from_json.to_yaml()), from_json);
    assert_eq!(from_json.on, from_file.on);
    assert_eq!(from_json.steps, from_file.steps);
}

#[test]
fn everything_wrong_is_said_at_once_with_its_place() {
    let found = wrong(
        "name: a b\non:\n  pol:\n    run: x\nsteps:\n  - uses: notfy\n  - run: x\n    retries: 3\n",
    );
    let places: Vec<_> = found.iter().map(|(_, at, _)| at.as_str()).collect();
    assert_eq!(
        places,
        ["name", "on.pol", "steps[0].uses", "steps[1].retries"]
    );
    assert_eq!((found[0].0, found[2].0, found[3].0), (1, 6, 8));
    assert!(matches!(&found[1].2, ProblemKind::UnknownKey { nearest: Some(n), .. } if n == "poll"));
    assert!(
        matches!(&found[2].2, ProblemKind::UnknownStepKind { nearest: Some(n), .. } if n == "notify")
    );
    let Err(RuleError::Problems(json)) = Rule::from_json(&json!({ "name": "x" }), &host()) else {
        panic!("it has no steps")
    };
    assert!(json.iter().all(|p| p.line.is_none()), "no file, no lines");
}

#[test]
fn what_only_github_has_is_refused_with_the_reason() {
    let jobs = "name: x\non: workflow_dispatch\njobs:\n  a: b\nsteps:\n  - run: a\n";
    assert!(matches!(one_wrong(jobs), ProblemKind::NoJobs { .. }));
    for inside in [
        "  - run: echo ${{ event.at }}\n",
        "  - uses: notify\n    with: { text: 'at ${{ event.at }}' }\n",
        "  - uses: notify\n    with: { text: '${{ event.at }}${{ event.at }}' }\n",
    ] {
        assert_eq!(wrong_step(inside), ProblemKind::Interpolated);
    }
    assert!(matches!(
        wrong_step("  - run: a\n    if: contains(event.at, 'x')\n"),
        ProblemKind::Condition(ConditionError::WriteAsMethod { .. })
    ));
}

#[test]
fn triggers_take_their_github_forms() {
    for (on, triggers) in [
        ("on: workflow_dispatch", 1),
        ("on: [workflow_dispatch, repository_dispatch]", 2),
        ("on:\n  workflow_dispatch:", 1),
        (
            "on:\n  schedule:\n    - cron: '0 9 * * 1-5'\n      timezone: Europe/Stockholm\n    - every: 5m\n    - at: 2030-01-01T09:00",
            3,
        ),
        (
            "on:\n  workflow_run: { workflows: [ci], types: [completed] }",
            1,
        ),
    ] {
        let rule = rule(&format!("name: x\n{on}\nsteps:\n  - run: a\n"));
        assert_eq!(rule.on.triggers.len(), triggers, "{on}");
    }
}

#[test]
fn a_trigger_that_could_never_fire_is_refused() {
    for on in [
        "on:\n  schedule:\n    cron: '60 * * * *'",
        "on:\n  schedule: { every: 5m, timezone: Mars/Base }",
        "on:\n  poll: { run: a, every: 100ms }",
        "on:\n  cooldown: 5m",
    ] {
        assert!(matches!(wrong_on(on), ProblemKind::Expected { .. }), "{on}");
    }
    assert!(matches!(
        wrong_on("on:\n  schedule: { every: 5m, cron: '* * * * *' }"),
        ProblemKind::Conflict { .. }
    ));
    assert!(matches!(
        wrong_on("on:\n  job: { id: b1 }"),
        ProblemKind::NotHeard { .. }
    ));
    assert!(matches!(
        wrong_on("on:\n  poll: { run: a, every: 5s, key: item.id }"),
        ProblemKind::Missing { .. }
    ));
}

#[test]
fn a_condition_reads_only_what_its_triggers_send() {
    let field = |on: &str| match wrong_on(on) {
        ProblemKind::UnknownField { name, field, .. } => format!("{name}.{field}"),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        field("on: { schedule: { every: 5m } }\nif: event.line == 'x'"),
        "event.line"
    );
    assert_eq!(
        field("on: workflow_dispatch\nif: rule.runz > 1"),
        "rule.runz"
    );
    assert!(matches!(
        wrong_on("on: workflow_dispatch\nif: steps.a.outcome == 'x'"),
        ProblemKind::Condition(ConditionError::UnknownName { .. })
    ));
    // What is inside an answer is open, and a loop's variable is its own.
    rule(
        "name: x\non:\n  poll: { run: a, every: 5s }\nif:\n  - event.json.a.b > 1\n  - event.json.c.exists(event, event.line == 'x')\n  - session.idle\nsteps:\n  - run: a\n",
    );
}

#[test]
fn each_item_is_named_by_an_expression() {
    let rule = rule(
        "name: x\non:\n  poll: { run: a, every: 5s, each: event.json, key: item.number }\nif: item.open\nsteps:\n  - run: a\n    env: { N: '${{ item.number }}' }\n",
    );
    assert_eq!(rule.concurrency.then, Then::Queue, "no item is merged away");
}

#[test]
fn a_step_reads_only_steps_that_have_ended() {
    let read = "  - run: b\n    if: steps.a.outcome == 'failure'\n";
    let first = "  - id: a\n    run: a\n";
    let back = "  - id: a\n    run: a\n    background: true\n";
    rule(&with_steps(&format!("{first}{read}")));
    for wait in ["  - wait: a\n", "  - wait: [a]\n", "  - wait-all:\n"] {
        rule(&with_steps(&format!("{back}{wait}{read}")));
    }
    assert!(matches!(
        wrong_step(&format!("{read}{first}")),
        ProblemKind::NoSuchStep { .. }
    ));
    for open in ["", "  - cancel: a\n"] {
        assert!(matches!(
            wrong_step(&format!("{back}{open}{read}")),
            ProblemKind::NotWaitedFor { .. }
        ));
    }
    for hidden in ["steps['a'].outcome == 'x'", "size(steps) > 1"] {
        assert_eq!(
            wrong_step(&format!("{first}  - run: b\n    if: \"{hidden}\"\n")),
            ProblemKind::WhichStep
        );
    }
    assert!(matches!(
        wrong_step(&format!(
            "{first}  - run: b\n    if: steps.a.outputz == 'x'\n"
        )),
        ProblemKind::UnknownField { .. }
    ));
}

#[test]
fn a_parallel_block_is_background_steps_and_a_wait() {
    let rule = rule(&with_steps(
        "  - parallel:\n      - { id: unit, run: a }\n      - { id: lint, run: b }\n  - uses: notify\n    with: { text: '${{ steps.unit.outcome }}' }\n",
    ));
    let background: Vec<_> = rule.steps.iter().map(|s| s.background).collect();
    assert_eq!(background, [true, true, false, false]);
    assert_eq!(rule.steps[2].action, Action::Wait(vec![0, 1]));
    assert!(matches!(
        wrong_step("  - parallel:\n      - run: a\n        background: true\n"),
        ProblemKind::Conflict { .. }
    ));
    assert!(matches!(
        wrong_step("  - parallel:\n      - wait-all:\n"),
        ProblemKind::Expected { .. }
    ));
}

#[test]
fn a_step_that_ends_the_job_is_last_and_alone() {
    let prompt = "  - uses: prompt\n    with: { prompt: hi }\n";
    let open = "  - id: a\n    run: a\n    background: true\n";
    for steps in [
        format!("{prompt}  - run: a\n"),
        format!("{open}{prompt}"),
        "  - parallel:\n    - uses: prompt\n      with: { prompt: hi }\n".to_string(),
    ] {
        assert!(matches!(wrong_step(&steps), ProblemKind::EndsTheJob { .. }));
    }
    for between in ["  - wait: a\n", "  - cancel: a\n"] {
        rule(&with_steps(&format!("{open}{between}{prompt}")));
    }
}

#[test]
fn a_step_kind_takes_what_it_says() {
    assert!(matches!(
        wrong_step("  - uses: notify\n"),
        ProblemKind::Missing { .. }
    ));
    assert!(matches!(
        wrong_step("  - uses: notify\n    with: { text: a, txt: b }\n"),
        ProblemKind::UnknownKey { .. }
    ));
    assert_eq!(
        wrong_step("  - uses: notify\n    with:\n      text: Fix issue #12 today\n"),
        ProblemKind::CutByComment
    );
    let given = rule(&with_steps(
        "  - uses: dispatch\n    with:\n      event-type: a\n      client-payload: { n: 5, v: 1.10, s: \"5\", at: '${{ event.at }}' }\n",
    ));
    let Action::Uses { with, .. } = &given.steps[0].action else {
        panic!("a uses step")
    };
    let data = json!({ "event": { "at": 7 } });
    let filled = (with[1].1).fill(data.as_object().unwrap(), crate::JobStatus::Success);
    assert_eq!(
        filled.unwrap(),
        json!({ "n": 5, "v": "1.10", "s": "5", "at": 7 })
    );
}

#[test]
fn the_readmes_rule_loads() {
    let readme = include_str!("../../README.md");
    let yaml = (readme.split("```yaml\n").nth(1))
        .and_then(|rest| rest.split("```").next())
        .expect("it shows a rule");
    let host = Host::new().step("slack", StepKind::new().needs("text"));
    let rule = Rule::from_yaml(yaml, &host).unwrap();
    assert_eq!(rule.steps.len(), 2);
}

/// Whatever is wrong with a rule, it says something.
#[test]
fn a_rule_that_does_not_load_always_says_why() {
    let pieces = [
        "name: x\n",
        "name:\n",
        "on: poll\n",
        "on:\n",
        "on: []\n",
        "on: {}\n",
        "on: { poll: { run: a, every: 5s } }\n",
        "on: { schedule: }\n",
        "on: { schedule: [] }\n",
        "on: { workflow_run: }\n",
        "on: { settle-max: 5s, poll: }\n",
        "if: a\n",
        "if: []\n",
        "steps: x\n",
        "steps: []\n",
        "steps:\n",
        "steps:\n  - \n",
        "steps: [[]]\n",
        "steps:\n  - run: a\n",
        "steps:\n  - wait: q\n",
        "steps:\n  - cancel: [a, b]\n",
        "steps:\n  - uses: notify\n    with: x\n",
        "steps:\n  - parallel: x\n",
        "steps:\n  - parallel: []\n",
        "env: { 1a: b }\n",
        "env: x\n",
        "concurrency: { group: }\n",
        "defaults: { run: x }\n",
        "max-chain: 0\n",
    ];
    let mut loaded = 0;
    for a in pieces {
        for b in pieces {
            for c in pieces {
                match Rule::from_yaml(&format!("{a}{b}{c}"), &host()) {
                    Ok(rule) => {
                        assert!(!rule.steps.is_empty(), "{a}{b}{c}");
                        assert!(!rule.on.triggers.is_empty(), "{a}{b}{c}");
                        loaded += 1;
                    }
                    Err(RuleError::Problems(p)) => assert!(!p.is_empty(), "{a}{b}{c}"),
                    Err(_) => {}
                }
            }
        }
    }
    assert!(loaded > 0);
}
