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

`slack` is a step kind of your own program. You name it, and you do it:

```rust
use haest_automations::{Effect, Engine, Host, Rule, RuleError, StepKind};

fn main() -> Result<(), RuleError> {
    let host = Host::new().step("slack", StepKind::new().needs("text"));
    let rule = Rule::from_yaml(
        "name: hello\non: { schedule: { every: 1h } }\nsteps:\n  - uses: slack\n    with: { text: hi }\n",
        &host,
    )?;

    // No clock, no threads: you say what time it is, and do what it asks.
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
| Wakes on | `schedule` (cron with a time zone, an interval, a point in time), `poll`, `command` (each line), `job`, `repository_dispatch`, `workflow_dispatch` (by hand, with inputs), `workflow_run` |
| Holds back | `cooldown`, `settle` (debounce), `for`, `fire: rise` or `change`, `concurrency` groups, `max-per-hour`, `max-chain` against loops, `stop-after` |
| Conditions | [CEL](https://cel.dev): a wrong name is an error when the rule loads, and it cannot run long |
| Steps | outputs, `if`, `failure()`, `always()`, `continue-on-error`, `timeout-minutes`, `background`, `wait`, `wait-all`, `cancel`, `parallel` |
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
- Schedules are in local time unless `timezone` says otherwise.

## Features

| Feature | |
|---|---|
| `rules` (default) | rules, conditions and the engine |
| none | the cron parser alone: `Cron` and `Zone` |
