use serde_json::json;

use super::*;
use crate::{
    ConditionError, StepKind, YamlError,
    condition::{Clock, Data, JobStatus},
};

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
    rule(&with_steps(&format!(
        "{first}  - run: b\n    if: steps['a'].outcome == 'x'\n"
    )));
    for hidden in ["steps[event.at].outcome == 'x'", "size(steps) > 1"] {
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
    let cancel = "  - cancel: a\n";
    assert!(matches!(
        wrong_step(&format!("{open}{cancel}{prompt}")),
        ProblemKind::EndsTheJob { .. }
    ));
    for wait in ["  - wait: a\n", "  - wait-all:\n"] {
        rule(&with_steps(&format!("{open}{wait}{prompt}")));
        rule(&with_steps(&format!("{open}{cancel}{wait}{prompt}")));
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
    let clock = Clock::new();
    let data = Data::new(&clock, data.as_object().unwrap(), JobStatus::Success);
    let filled = with[1].1.fill(&data);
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

/// What is wrong with a trigger or a step is said once, there.
#[test]
fn one_mistake_is_one_problem() {
    let poll =
        "name: x\non:\n  poll: { run: a, every: 5 }\nif: event.json > 1\nsteps:\n  - run: a\n";
    assert!(matches!(one_wrong(poll), ProblemKind::Expected { .. }));
    let step = "  - id: a\n    uses: nosuch\n  - run: b\n    if: steps.a.outcome == 'failure'\n";
    assert!(matches!(
        wrong_step(step),
        ProblemKind::UnknownStepKind { .. }
    ));
    let input = "name: x\non:\n  workflow_dispatch: { inputs: { n: { type: nomber } } }\nif: inputs.n > 1\nsteps:\n  - run: a\n";
    assert!(matches!(one_wrong(input), ProblemKind::Expected { .. }));
    let found = wrong(&with_steps("  - run: a\nfoo:\n  a: b\n"));
    assert_eq!(found[0].0, 5, "the line of the key, not of what is in it");
    assert_eq!(
        wrong("name:\non: workflow_dispatch\nsteps:\n  - run: a\n")[0].0,
        1
    );
}

#[test]
fn a_name_in_quotes_and_an_input_are_checked_too() {
    for wrong in ["event['nmae'] == 'a'", "inputs.nope == 'a'"] {
        let on = format!("on: workflow_dispatch\nif: \"{wrong}\"");
        assert!(
            matches!(wrong_on(&on), ProblemKind::UnknownField { .. }),
            "{wrong}"
        );
    }
}

/// An item carries itself, not the whole answer, and none is made one with
/// another.
#[test]
fn what_would_lose_an_item_is_refused() {
    let each = |more: &str, step: &str| {
        format!(
            "name: x\non:\n  poll: {{ run: a, every: 5s, each: event.json, key: item.n }}\n{more}steps:\n  - run: a\n    env: {{ N: '${{{{ {step} }}}}' }}\n"
        )
    };
    rule(&each("if: event.json.size() > 1\n", "item.n"));
    assert!(matches!(
        one_wrong(&each("", "event.json.size()")),
        ProblemKind::UnknownField { .. }
    ));
    for merges in [
        "  settle: 5s\n",
        "concurrency: { cancel-in-progress: true }\n",
    ] {
        assert!(matches!(
            one_wrong(&each(merges, "item.n")),
            ProblemKind::Conflict { .. }
        ));
    }
}

/// Every size has an end, and what loads can be saved and loaded again.
#[test]
fn a_rule_has_an_end_in_every_direction() {
    let parallel = format!("  - parallel:\n{}", "      - run: a\n".repeat(3000));
    let conditions: String = (0..5000)
        .map(|n| format!("  - event.count > {n}\n"))
        .collect();
    let names: String = (0..101).map(|n| format!("  A{n}: b\n")).collect();
    for yaml in [
        with_steps(&parallel),
        with_steps(&"  - run: a\n".repeat(101)),
        format!("name: x\non: workflow_dispatch\nif:\n{conditions}steps:\n  - run: a\n"),
        format!("name: x\non: workflow_dispatch\nenv:\n{names}steps:\n  - run: a\n"),
    ] {
        assert!(matches!(one_wrong(&yaml), ProblemKind::Expected { .. }));
    }
    let long = with_steps(&format!(
        "  - uses: dispatch\n    with: {{ event-type: a, client-payload: [{}1] }}\n",
        "1,".repeat(60_000)
    ));
    let key = with_steps(&format!(
        "  - uses: dispatch\n    with:\n      event-type: a\n      client-payload:\n        ? {}\n        : b\n",
        "k".repeat(1500)
    ));
    let error = |yaml: &str| Rule::from_yaml(yaml, &host()).unwrap_err();
    assert_eq!(error(&long), RuleError::Yaml(YamlError::TooLong));
    assert_eq!(error(&key), RuleError::Yaml(YamlError::LongKey { line: 8 }));
    let deep = (0..1000).fold(json!(1), |inside, _| json!([inside]));
    let deep = Rule::from_json(&json!({ "name": deep }), &host()).unwrap_err();
    assert!(deep.to_string().contains("levels deep"), "{deep}");
}

#[test]
fn a_number_in_json_stays_a_number() {
    let data = json!([
        0.1,
        1e300,
        5e-324,
        123_456_789.123_456_79,
        0.30000000000000004,
        u64::MAX
    ]);
    let json = json!({
        "name": "x",
        "on": "workflow_dispatch",
        "steps": [{ "uses": "dispatch", "with": { "event-type": "a", "client-payload": data } }],
    });
    let rule = Rule::from_json(&json, &host()).unwrap();
    let Action::Uses { with, .. } = &rule.steps[0].action else {
        panic!("a uses step")
    };
    let clock = Clock::new();
    let nothing = Data::new(&clock, &serde_json::Map::new(), JobStatus::Success);
    let payload = with.iter().find(|(name, _)| name == "client-payload");
    assert_eq!(payload.unwrap().1.fill(&nothing).unwrap(), data);
}

/// The host may do a step another way than when the rule was read before.
#[test]
fn the_same_text_read_for_another_host_is_another_rule() {
    let yaml = with_steps("  - uses: notify\n    with: { text: a }\n");
    let step = StepKind::new().needs("text").repeatable();
    let other = Rule::from_yaml(&yaml, &Host::new().step("notify", step)).unwrap();
    assert_ne!(rule(&yaml), other);
}

/// What is approved is what runs, wherever a rule has a command.
#[test]
fn a_rule_says_what_it_runs_and_whether_it_holds() {
    let rule = rule(
        "name: x\non:\n  poll: { run: a, every: 1m }\n  command: { run: b }\nhold: true\nsteps:\n  - run: c\n  - parallel:\n      - run: d\n      - uses: notify\n        with: { text: hello }\n",
    );
    let commands: Vec<_> = rule.commands().map(|c| c.script.run).collect();
    assert_eq!(commands, ["a", "b", "c", "d"]);
    assert_eq!(rule.uses().collect::<Vec<_>>(), ["notify"]);
    assert!(rule.holds());
    let plain = with_steps("  - run: a\n");
    assert!(!self::rule(&plain).holds());
    assert_ne!(
        self::rule(&plain),
        self::rule(&format!("{plain}hold: true\n"))
    );
}

/// Everything that changes what a command does is there to approve.
#[test]
fn a_command_comes_with_its_shell_its_directory_and_its_environment() {
    let rule = rule(
        "name: x\non: workflow_dispatch\nenv:\n  PATH: ./bin\n  WHY: ${{ event.trigger }}\n  N: 2\ndefaults:\n  run: { shell: bash, working-directory: sub }\nsteps:\n  - run: a\n",
    );
    let command = rule.commands().next().unwrap();
    assert_eq!(command.script.shell.as_deref(), Some("bash"));
    assert_eq!(command.script.working_directory.as_deref(), Some("sub"));
    let env = [
        ("PATH", "./bin"),
        ("WHY", "${{ event.trigger }}"),
        ("N", "2"),
    ];
    assert_eq!(
        command.env,
        env.map(|(name, value)| (name.to_string(), value.to_string()))
    );
}

/// Neither a shell with a command in it nor data in a variable that says
/// what runs.
#[test]
fn nothing_but_the_command_says_what_runs() {
    for shell in ["touch x; sh", "bash -e", "-c", "$SHELL", "''"] {
        let step = format!("  - run: a\n    shell: {shell}\n");
        let default = format!(
            "{}defaults: {{ run: {{ shell: \"{shell}\" }} }}\n",
            with_steps("  - run: a\n")
        );
        for yaml in [with_steps(&step), default] {
            let what = one_wrong(&yaml);
            assert!(matches!(what, ProblemKind::Expected { .. }), "{what}");
        }
    }
    for name in ["PATH", "BASH_ENV", "LD_PRELOAD", "DYLD_INSERT_LIBRARIES"] {
        let step = |value| with_steps(&format!("  - run: a\n    env: {{ {name}: \"{value}\" }}\n"));
        let what = one_wrong(&step("${{ event.trigger }}"));
        assert!(what.to_string().starts_with(&format!("`{name}`")), "{what}");
        rule(&step("./bin"));
    }
}

#[test]
fn a_step_s_orders_are_written_in_the_rule() {
    let host = Host::new().step("ask", StepKind::new().needs_written("order").takes("about"));
    let read = |with: &str| {
        let steps = format!("  - uses: ask\n    with: {{ {with} }}\n");
        Rule::from_yaml(&with_steps(&steps), &host).map_err(|e| e.to_string())
    };
    assert!(read("order: look, about: '${{ event.trigger }}'").is_ok());
    let wrong = read("order: '${{ event.trigger }}'").unwrap_err();
    assert!(
        wrong.contains("with.order: this must be written here"),
        "{wrong}"
    );
    assert!(read("about: x").unwrap_err().contains("`order` is missing"));
}

#[test]
fn a_host_gives_the_rules_that_name_no_end_one() {
    let host = Host::new().stop_after(std::time::Duration::from_secs(60));
    let stop = |on: &str| {
        let yaml = format!("name: x\non: {on}\nsteps:\n  - run: a\n");
        Rule::from_yaml(&yaml, &host).unwrap().on.stop
    };
    let after = |seconds| Some(Stop::After(std::time::Duration::from_secs(seconds)));
    assert_eq!(stop("repository_dispatch"), after(60));
    assert_eq!(
        stop("{ schedule: { every: 1h }, stop-after: 1h }"),
        after(3600)
    );
}

#[test]
fn the_status_of_an_early_end_is_checked_when_it_is_written_out() {
    let yaml = |with| {
        format!("name: x\non: workflow_dispatch\nsteps:\n  - uses: exit\n    with: {{ {with} }}\n")
    };
    let wrong = yaml("status: warn");
    assert!(
        matches!(one_wrong(&wrong), ProblemKind::Expected { what } if what.contains("warning"))
    );
    for good in [
        "status: warning",
        "message: done",
        "status: '${{ event.trigger }}'",
    ] {
        rule(&yaml(good));
    }
}

#[test]
fn what_is_watched_is_checked_when_the_rule_is_read() {
    let on = |on: &str| format!("name: x\non:\n  {on}\nsteps:\n  - run: a\n");
    for good in [
        "file: { paths: 'src/**/*.rs' }",
        "file: { paths: ['*.{a,b}', ~/x/*], paths-ignore: b/**, types: created, every: 5s, self-events: true }",
        "process: { pid: 4231 }",
        "socket: { path: run/x.sock }",
    ] {
        let rule = rule(&on(good));
        assert_eq!(Rule::from_yaml(rule.to_yaml(), &host()).unwrap(), rule);
    }
    for (bad, says) in [
        ("file: { types: created }", "`paths` is missing"),
        ("file: { paths: 'a/[b' }", "a pattern"),
        ("file: { paths: '!a' }", "paths-ignore"),
        ("file: { paths: '../a' }", "without `..`"),
        ("file: { paths: a, every: 10ms }", "at least `1s`"),
        ("process: { pid: 0 }", "the number of a process"),
        ("process: { pid: 4294967295 }", "the number of a process"),
        ("socket: { path: '' }", "must be text"),
    ] {
        let what = one_wrong(&on(bad)).to_string();
        assert!(what.contains(says), "{bad}: {what}");
    }
}

#[test]
fn quiet_needs_something_that_can_be_quiet() {
    assert!(matches!(
        wrong_on("on: { quiet: 5m }"),
        ProblemKind::Expected { .. }
    ));
    assert!(matches!(
        wrong_on("on: { quiet: 0s, poll: { run: a, every: 1m } }"),
        ProblemKind::Expected { .. }
    ));
    rule(
        "name: x\non: { quiet: 5m, poll: { run: a, every: 1m } }\nif: event.trigger == 'quiet' && event.seconds > 1\nsteps:\n  - run: a\n",
    );
}

#[test]
fn an_event_of_the_programs_own_is_checked_as_the_others_are() {
    use crate::EventKind;
    let order = EventKind::new().types(["paid", "sent"]).fields(["total"]);
    let host = host().event("order", order);
    let read = |on: &str, when: &str| {
        let yaml = format!("name: x\non: {on}\nif: {when}\nsteps:\n  - run: a\n");
        Rule::from_yaml(&yaml, &host)
    };
    read("order", "event.total > 1 && event.type == 'paid'").unwrap();
    read(
        "{ order: { types: [paid, sent] } }",
        "event.trigger == 'order'",
    )
    .unwrap();
    for (on, when, says) in [
        ("{ order: { types: payed } }", "true", "paid"),
        ("{ order: { kinds: paid } }", "true", "kinds"),
        ("ordre", "true", "order"),
        ("order", "event.sum > 1", "total"),
        // Another trigger's field.
        ("order", "event.line == 'a'", "total"),
    ] {
        let error = read(on, when).unwrap_err().to_string();
        assert!(error.contains(says), "{on} / {when}: {error}");
    }
    let unknown = format!(
        "{}",
        Rule::from_yaml("name: x\non: order\nsteps:\n  - run: a\n", &Host::new()).unwrap_err()
    );
    assert!(unknown.contains("order"), "{unknown}");
}

#[test]
fn a_choice_of_a_step_is_written_in_the_rule() {
    let kind = StepKind::new()
        .needs("do")
        .takes_one_of("may", ["read", "write"]);
    let host = host().step("agent", kind);
    let read = |may: &str| {
        let yaml = with_steps(&format!(
            "  - uses: agent\n    with: {{ do: a, may: {may} }}\n"
        ));
        Rule::from_yaml(&yaml, &host)
    };
    let rule = read("write").unwrap();
    assert_eq!(rule.written("agent", "may").collect::<Vec<_>>(), ["write"]);
    assert_eq!(rule.written("other", "may").count(), 0);
    let wrong = read("all").unwrap_err().to_string();
    assert!(wrong.contains("`read` or `write`"), "{wrong}");
    // Data from outside picks none.
    let wrong = read("'${{ event.trigger }}'").unwrap_err().to_string();
    assert!(wrong.contains("written here"), "{wrong}");
}

/// What a rule may cost is written out in it, and the step never sees it.
#[test]
fn what_a_rule_may_cost_is_an_amount() {
    let host = Host::new().step("dear", StepKind::new().spends());
    let read = |with: &str| {
        let yaml = with_steps(&format!("  - uses: dear\n    with: {{ {with} }}\n"));
        Rule::from_yaml(&yaml, &host)
    };
    for good in ["max-daily-usd: 0.5", "max-daily-usd: '$0.5'"] {
        let rule = read(good).unwrap();
        let Action::Uses { with, most_usd, .. } = &rule.steps[0].action else {
            panic!("a uses step")
        };
        assert_eq!((with.len(), *most_usd), (0, Some(0.5)));
    }
    for bad in ["0", "-1", "nan", "inf", "much", "'${{ event.at }}'"] {
        assert!(read(&format!("max-daily-usd: {bad}")).is_err(), "{bad}");
    }
}

/// `secrets`: a command each, for the `env` of a `run` step and nothing else.
#[test]
fn a_secret_stands_in_an_env_and_its_command_is_approved() {
    let with = |env: &str| {
        format!(
            "name: x\non: workflow_dispatch\nsecrets: {{ KEY: print-key }}\nenv: {{ {env} }}\nsteps:\n  - run: a\n    env: {{ MINE: \"${{{{ secrets.KEY }}}}\" }}\n"
        )
    };
    let read = rule(&with("OTHER: 1"));
    let commands: Vec<_> = read.commands().collect();
    assert_eq!(commands[0].script.run, "print-key");
    let env = |name: &str, value: &str| (name.to_string(), value.to_string());
    assert_eq!(
        commands[1].env,
        [env("OTHER", "1"), env("MINE", "${{ secrets.KEY }}")]
    );
    assert_eq!(rule(read.to_yaml()), read);

    for wrong in ["A: '${{ secrets.KEI }}'", "PATH: '${{ secrets.KEY }}'"] {
        one_wrong(&with(wrong));
    }
    let step = "  - uses: notify\n    with: { text: '${{ secrets.KEY }}' }\n";
    one_wrong(&with("A: 1").replace("  - run: a\n", &format!("{step}  - run: a\n")));
    let none = Rule::from_yaml(&with("A: 1"), &host().without_secrets()).unwrap_err();
    assert!(none.to_string().contains("$(command)"), "{none}");
}
