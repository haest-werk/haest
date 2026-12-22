//! A program of its own around the rules, with no haest in it: it runs a rule
//! file, has one kind of step the rules may use (`uses: say`), prints what
//! happens, and goes on where it stood when it is started again.
//!
//! `cargo run -p haest-automations --example run_file --features watch -- my-rule.yml`
//!
//! With no file it runs the rule below once and ends.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "an example shows on the terminal what it does"
)]

use std::{error::Error, path::Path, time::Duration};

use haest_automations::{
    Entry, Host, Notice, Outcome, Over, Program, Rule, Runner, Saved, StepEnd, StepKind, StepRun,
    Store, What,
};
use serde_json::Map;
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::mpsc,
};

const DEMO: &str = r#"
name: queue-full
on:
  poll:
    run: echo 93
    every: 1m
if: event.json > 90
steps:
  - id: oldest
    run: echo "order 1041"
  - uses: say
    with: { text: "${{ steps.oldest.outputs.stdout }}" }
"#;

/// The program: what `uses: say` does, and where the rules are kept.
struct Speaker {
    store: Store,
    /// Hears how each run ended.
    ended: mpsc::UnboundedSender<Outcome>,
}

impl Program for Speaker {
    async fn step(&self, step: StepRun) -> StepEnd {
        // `Host` below names one kind, so no other comes here.
        println!("{} says {}", step.rule, step.with["text"]);
        StepEnd::ok(Map::new())
    }

    fn save(&self, saved: &Saved) {
        if let Err(e) = self.store.save(saved) {
            eprintln!("{} is not kept: {e}", saved.name());
        }
    }

    fn over(&self, rule: &Rule, _why: Over) {
        if let Err(e) = self.store.remove(rule.name()) {
            eprintln!("{} is still kept: {e}", rule.name());
        }
    }

    fn record(&self, entry: &Entry) {
        println!("  [{}] {:?}", entry.rule, entry.what);
        if let What::Ran { conclusion, .. } = &entry.what {
            let _ = self.ended.send(*conclusion);
        }
    }

    fn tell(&self, rule: &str, notice: &Notice) {
        eprintln!("{rule}: {notice:?}");
    }
}

/// A runner with the rule in `yaml`, which goes on where `state` says it stood.
fn start(
    yaml: &str,
    state: &Path,
) -> Result<(Runner<Speaker>, mpsc::UnboundedReceiver<Outcome>), Box<dyn Error>> {
    let host = Host::new().step("say", StepKind::new().needs("text"));
    let rule = Rule::from_yaml(yaml, &host)?;
    let store = Store::open(state)?;
    let kept = store.load()?;
    let (ended, ends) = mpsc::unbounded_channel();
    let runner = Runner::new(Speaker { store, ended });
    for (path, why) in &kept.unreadable {
        eprintln!("{} does not read: {why}", path.display());
    }
    // `restore` goes on with every rule it is given; another file's stay out.
    let name = rule.name().to_string();
    let kept = kept.rules.into_iter().filter(|saved| saved.name() == name);
    for (saved, why) in runner.restore(kept, [rule], &host) {
        eprintln!("{} does not load any more: {why}", saved.name());
    }
    Ok((runner, ends))
}

/// The rule above, until its first run ended.
async fn demo() -> Result<Outcome, Box<dyn Error>> {
    let state = tempfile::tempdir()?;
    let (runner, mut ends) = start(DEMO, state.path())?;
    let end = tokio::time::timeout(Duration::from_secs(30), ends.recv()).await?;
    let end = end.ok_or("the runner is gone")?;
    runner.stop().await;
    Ok(end)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Some(file) = std::env::args().nth(1) else {
        println!("it ended: {}", demo().await?);
        return Ok(());
    };
    let mut interrupt = signal(SignalKind::interrupt())?;
    let (runner, _) = start(&std::fs::read_to_string(&file)?, Path::new(".automations"))?;
    println!("{file} is armed. Ctrl+C stops it.");
    interrupt.recv().await;
    runner.stop().await;
    Ok(())
}

#[tokio::test]
async fn the_demo_runs_to_its_end() -> Result<(), Box<dyn Error>> {
    assert_eq!(demo().await?, Outcome::Success);
    Ok(())
}
