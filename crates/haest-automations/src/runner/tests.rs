//! The runner with real processes.

mod trouble;
mod watch;

use std::time::Instant;

use super::*;
use crate::{Entry, Notice, Outcome, Over, StepKind, What};

/// Notes everything it is told.
#[derive(Default)]
struct Told {
    did: Mutex<Vec<String>>,
    saved: Mutex<HashMap<String, Saved>>,
}

struct Notes(Arc<Told>);

impl Program for Notes {
    async fn step(&self, step: StepRun) -> StepEnd {
        let text = step.with.get("text").cloned().unwrap_or_default();
        held(&self.0.did).push(format!("said {text}"));
        if step.kind == "hang" {
            std::future::pending::<()>().await;
        }
        StepEnd::ok(Map::new())
    }

    async fn follow(&self, job: String, lines: Lines) -> io::Result<i32> {
        lines.line(&format!("from {job}"));
        Ok(0)
    }

    fn save(&self, saved: &Saved) {
        held(&self.0.saved).insert(saved.name().into(), saved.clone());
    }

    fn over(&self, rule: &Rule, _: Over) {
        held(&self.0.did).push(format!("{} is over", rule.name()));
    }

    fn record(&self, entry: &Entry) {
        if let What::Ran { conclusion, .. } = entry.what {
            held(&self.0.did).push(format!("{}: {conclusion}", entry.rule));
        }
    }

    fn tell(&self, _: &str, notice: &Notice) {
        held(&self.0.did).push(format!("{notice:?}"));
    }
}

fn host() -> Host {
    Host::new()
        .step("say", StepKind::new().takes("text"))
        .step("hang", StepKind::new())
        .hears(crate::TriggerKind::Job)
}

fn runner(rules: &[&str]) -> (Runner<Notes>, Arc<Told>) {
    let told = Arc::new(Told::default());
    let runner = Runner::new(Notes(told.clone()));
    for yaml in rules {
        runner.add(Rule::from_yaml(yaml, &host()).unwrap_or_else(|e| panic!("{e}")));
    }
    (runner, told)
}

/// Wait until `done`, 10 s at most.
async fn until(what: &str, done: impl Fn() -> bool) {
    let begun = Instant::now();
    while !done() {
        assert!(begun.elapsed().as_secs() < 10, "it never came: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

impl Told {
    async fn hears(&self, what: &str) {
        let has = || held(&self.did).iter().any(|did| did == what);
        until(&format!("{what} in {:?}", held(&self.did)), has).await;
    }
}

const HELLO: &str = r#"
name: hello
on: repository_dispatch
steps:
  - id: a
    run: |
      read -r all || exit 1
      echo "{\"who\": \"$NAME\", \"all\": $all}"
    env: { NAME: '${{ event.client_payload }}' }
  - uses: say
    with: { text: '${{ steps.a.outputs.json.all.event.client_payload + steps.a.outputs.json.who }}' }
"#;

#[tokio::test]
async fn a_command_gets_the_event_and_hands_on_what_it_prints() {
    let (runner, told) = runner(&[HELLO]);
    runner.dispatch("go", json!("Ann"), Vec::new());
    told.hears("said \"AnnAnn\"").await;
    told.hears("hello: success").await;
    assert!(held(&told.saved).contains_key("hello"));
    assert_eq!(runner.status("hello").unwrap().running, 0);
}

#[tokio::test]
async fn time_polls_commands_and_jobs_wake_a_rule() {
    let rule = |name: &str, on: &str, text: &str| {
        format!(
            "name: {name}\non: {on}\nsteps:\n  - uses: say\n    with: {{ text: '${{{{ {text} }}}}' }}\n"
        )
    };
    let (runner, told) = runner(&[
        &rule("time", "{ schedule: { every: 1s } }", "event.trigger"),
        &rule(
            "poll",
            "{ poll: { run: echo 7, every: 1h, fire: every } }",
            "event.json",
        ),
        &rule(
            "lines",
            "{ command: { run: echo one; sleep 60 } }",
            "event.line",
        ),
        &rule("job", "{ job: { id: b1 } }", "event.line"),
    ]);
    for what in [
        "said 7",
        "said \"one\"",
        "said \"from b1\"",
        "job is over",
        "said \"schedule\"",
    ] {
        told.hears(what).await;
    }
    assert_eq!(runner.rules().len(), 3);
}

fn alive(pid: &str) -> bool {
    let pid = pid.trim().parse().ok();
    let pid = pid.and_then(rustix::process::Pid::from_raw);
    rustix::process::test_kill_process(pid.expect("a number")).is_ok()
}

/// A command whose child writes its number down and goes on for a minute.
fn long(file: &std::path::Path) -> String {
    format!("sh -c 'echo $$ > {}; sleep 60; true'; true", file.display())
}

fn written(file: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(file)
        .ok()
        .filter(|t| t.ends_with('\n'))
}

/// A path of this test's own, removed at its end.
struct File(std::path::PathBuf);

impl File {
    fn new(name: &str) -> Self {
        let name = format!("haest-automations-{}-{name}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&path);
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// With all that it started: `sh` alone being killed leaves the rest.
#[tokio::test]
async fn a_cancelled_command_is_gone_with_its_children() {
    let file = File::new("cancel");
    let yaml = format!(
        "name: x\non: repository_dispatch\nsteps:\n  - run: \"{}\"\n  - uses: say\n    if: cancelled()\n    with: {{ text: bye }}\n",
        long(&file.0)
    );
    let (runner, told) = runner(&[&yaml]);
    runner.dispatch("go", Value::Null, Vec::new());
    until("its number", || written(&file.0).is_some()).await;
    let pid = written(&file.0).unwrap();
    assert!(alive(&pid));
    runner.cancel("x", None);
    told.hears("said \"bye\"").await;
    told.hears("x: cancelled").await;
    until("its end", || !alive(&pid)).await;
}

#[tokio::test]
async fn the_last_runner_gone_stops_everything() {
    let file = File::new("drop");
    let yaml = format!(
        "name: x\non:\n  command: {{ run: \"{}\" }}\n  repository_dispatch:\nsteps:\n  - uses: hang\n",
        long(&file.0)
    );
    let (runner, told) = runner(&[&yaml]);
    runner.dispatch("go", Value::Null, Vec::new());
    told.hears("said null").await;
    until("its number", || written(&file.0).is_some()).await;
    let pid = written(&file.0).unwrap();
    let other = runner.clone();
    drop(runner);
    assert!(alive(&pid));
    assert_eq!(other.status("x").unwrap().running, 1);
    drop(other);
    until("its end", || !alive(&pid)).await;
    until("the program let go", || Arc::strong_count(&told) == 1).await;
}

#[tokio::test]
async fn a_runner_stopped_leaves_nothing_behind_and_starts_nothing() {
    let file = File::new("stop");
    let yaml = format!(
        "name: x\non:\n  command: {{ run: \"{}\" }}\n  repository_dispatch:\nsteps:\n  - uses: say\n",
        long(&file.0)
    );
    let (runner, told) = runner(&[&yaml]);
    until("its number", || written(&file.0).is_some()).await;
    let weak = runner.downgrade();
    assert!(weak.upgrade().is_some());
    runner.stop().await;
    until("its end", || !alive(&written(&file.0).unwrap())).await;
    runner.dispatch("go", Value::Null, Vec::new());
    assert!(held(&told.did).is_empty(), "nor is the rule over");
    assert!(held(&told.saved).contains_key("x"));
    drop(runner);
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn what_was_saved_goes_on_in_another_runner() {
    let (first, told) = runner(&[
        "name: x\non: repository_dispatch\nsteps:\n  - uses: hang\n  - uses: say\n    if: failure()\n    with: { text: after }\n",
    ]);
    first.dispatch("go", Value::Null, Vec::new());
    told.hears("said null").await;
    drop(first);
    let saved: Vec<_> = held(&told.saved).values().cloned().collect();
    let (next, told) = runner(&[]);
    assert!(next.restore(saved.clone(), [], &host()).is_empty());
    told.hears("said \"after\"").await;
    assert!(held(&told.did)[0].contains("MayHaveRun"));
    let lost = next.restore(saved, [], &Host::new());
    assert!(matches!(lost[..], [(_, RuleError::Problems(_))]));
}

async fn command(run: &str) -> io::Result<Answer> {
    let mut command = Command::default();
    command.script.run = run.into();
    run_process(command, None).await
}

#[tokio::test]
async fn a_process_says_how_it_ended() {
    let answer = command("echo out; echo err >&2; exit 3").await.unwrap();
    assert_eq!(answer, Answer::new(3, "out\n", "err\n"));
    assert_eq!(command("kill -9 $$").await.unwrap().exit_code, 137);
    let mut nowhere = Command::default();
    nowhere.script.shell = Some("/no/such/shell".into());
    assert!(
        run_process(nowhere, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("did not start")
    );
}

/// Something left behind holds the output open.
#[tokio::test]
async fn a_command_that_leaves_something_running_is_over_all_the_same() {
    let begun = Instant::now();
    let answer = command("sleep 60 & echo $!").await.unwrap();
    assert!(begun.elapsed().as_secs() < 10);
    until("its end", || !alive(&answer.stdout)).await;
}

#[test]
fn a_step_that_fails_says_why() {
    let end = end_of(Ok(Answer::new(2, "{\"a\": 1}", "no\nsuch file\n\n")));
    assert_eq!(end.error.as_deref(), Some("exit code 2: such file"));
    assert_eq!(end.outputs["json"], json!({ "a": 1 }));
    assert_eq!(end.outputs["exit_code"], 2);
    assert!(!end.ok);
    assert_eq!(Outcome::Failure.as_str(), "failure");
}

/// A secret reaches the command, and no output of it.
#[tokio::test]
async fn a_secret_is_given_to_the_step_and_hidden_in_what_it_prints() {
    let rule = |secret: &str| {
        format!(
            r#"
name: x
on: workflow_dispatch
secrets: {{ KEY: "{secret}" }}
steps:
  - id: a
    run: |
      echo "${{#KEY}} $KEY"
      echo "$KEY" >&2
    env: {{ KEY: '${{{{ secrets.KEY }}}}' }}
  - uses: say
    with: {{ text: '${{{{ steps.a.outputs.stdout + steps.a.outputs.stderr }}}}' }}
"#
        )
    };
    let (runner, told) = runner(&[&rule("echo hunter22")]);
    runner.run("x", &Map::new()).unwrap();
    told.hears("said \"8 ******\"").await;

    for (secret, why) in [
        ("true", "printed nothing"),
        ("echo no >&2; exit 3", "exit code 3: no"),
    ] {
        runner.add(Rule::from_yaml(&rule(secret), &host()).unwrap());
        runner.run("x", &Map::new()).unwrap();
        let failed = || {
            let log = runner.log("x");
            log.iter().any(
                |l| matches!(&l.entry.what, What::Step { error: Some(e), .. } if e.contains(why)),
            )
        };
        until(why, failed).await;
    }
}

/// Another thread may do any of it.
#[expect(dead_code, reason = "that it compiles is the test")]
fn its_futures_are_send(runner: &Runner<Notes>, rule: Rule) {
    fn is_send<T: Send>(_: T) {}
    is_send(runner.stop());
    is_send(rehearse(runner.program(), rule, "".as_ref()));
    is_send(run_process(Command::default(), None));
}
