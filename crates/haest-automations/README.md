# haest-automations

**Experimental.** The API may change in any release.

Automations as files: when something happens, if a condition holds, run some
steps. The syntax is GitHub Actions', key for key wherever the thing is the
same. It depends on no other haest crate and knows nothing of language models.

```yaml
name: disk-full
on:
  poll:
    run: df -P / | awk 'NR==2 { print $5+0 }'
    every: 5m
    for: 10m            # it must stay true this long
  cooldown: 6h
if: event.json > 90
steps:
  - id: largest
    run: du -sh ~/* | sort -h | tail -5
  - uses: slack
    with:
      text: ${{ steps.largest.outputs.stdout }}
```

`slack` is a step kind of your own program. You name it and you do it; the
`runner` feature does the rest:

```rust,no_run
use haest_automations::{Host, Program, Rule, Runner, Saved, StepEnd, StepKind, StepRun};

struct Bot;

impl Program for Bot {
    async fn step(&self, step: StepRun) -> StepEnd {
        match step.kind.as_str() {
            "slack" => println!("#ops: {}", step.with["text"]),
            other => return StepEnd::failed(format!("no step {other}"), Default::default()),
        }
        StepEnd::ok(Default::default())
    }

    // Keep it, and after a restart hand it to `Runner::restore`.
    fn save(&self, saved: &Saved) {
        let _ = std::fs::write(
            format!("state/{}.json", saved.name()),
            serde_json::to_vec(saved).unwrap_or_default(),
        );
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = Host::new().step("slack", StepKind::new().needs("text"));
    let runner = Runner::new(Bot);
    runner.add(Rule::from_yaml(&std::fs::read_to_string("disk-full.yml")?, &host)?);
    std::future::pending().await
}
```

Commands run as processes of their own, get the event as JSON on their
standard input, and hand on what they print (`outputs.stdout`,
`outputs.json`). A program with a sandbox runs them its own way
(`Program::run`).

Without the feature there is the engine alone: no clock, no threads, no disk.
You say what time it is, and do what it asks:

```rust
use haest_automations::{Effect, Engine, Host, Rule, RuleError};

fn main() -> Result<(), RuleError> {
    let rule = Rule::from_yaml(
        "name: hello\non: { schedule: { every: 1h } }\nsteps:\n  - run: ./backup.sh\n",
        &Host::new(),
    )?;
    let mut engine = Engine::new();
    let mut now = 1_800_000_000_000;
    let mut effects = engine.add(now, rule);
    now = engine.next_deadline().unwrap_or(now);
    effects.extend(engine.tick(now));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Start { .. })));
    Ok(())
}
```

## What it does

| | |
|---|---|
| Wakes on | `schedule` (cron with a time zone, an interval, a point in time), `poll`, `command` (each line), `job`, `file`, `process` (its end), `socket` (each line), `repository_dispatch`, `workflow_dispatch` (by hand, with inputs), `workflow_run`, `quiet` (nothing from the others for a while), and what your program names (`Host::event`) |
| Holds back | `cooldown`, `settle` (debounce), `for`, `fire: rise` or `change`, `concurrency` groups, `max-per-hour`, `max-chain` against loops (a rule does not hear the files its own run wrote), `stop-after` |
| Conditions | [CEL](https://cel.dev): a wrong name is an error when the rule loads, and it cannot run long |
| Steps | outputs, `if`, `failure()`, `always()`, `continue-on-error`, `timeout-minutes`, `background`, `wait`, `wait-all`, `cancel`, `parallel`, `uses: exit` to end a run early |
| After a crash | goes on from what you saved: a step that may have run is not run twice |
| Explains itself | every event gets one entry in the log that says why the rule fired or did not |

## Where it differs from GitHub

- A rule is one job on one machine: `steps` sit at the top, and there is no
  `jobs`, `runs-on` or `matrix`.
- `${{ }}` is a whole value of `env` or `with`, never part of a command. Data
  from outside has no script to break out of.
- YAML that could mean something other than it says is refused: `if: !ok`,
  `text: Fix issue #12`. Nothing is guessed: `1.10` stays `1.10`.
- Unknown keys are errors, with the line and the nearest known one.
- `uses: exit` ends the run where GitHub needs an `if` on every step after it:
  `status` is `success` (nothing more to do), `warning` (you are told) or
  `failure`, and `message` says why. Steps with `if: always()` still run.
- Schedules are in local time unless `timezone` says otherwise.

## Features

| Feature | |
|---|---|
| `rules` (default) | rules, conditions and the engine |
| `runner` | the engine on tokio, with commands as processes |
| `watch` | `on.file` hears from the system what changed; without it, it looks every 5 s |
| none | the cron parser alone: `Cron` and `Zone` |
