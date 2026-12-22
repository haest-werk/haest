//! A program that panics, blocks or is slow, and commands that leave
//! something behind.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

use super::*;

/// What the program did.
#[derive(Default)]
struct Probe {
    said: AtomicUsize,
    hung: AtomicUsize,
    let_go: AtomicBool,
    /// A step ran while the cancelled one was still there.
    overlapped: AtomicBool,
    /// The time was asked with the rules not locked.
    unlocked: AtomicBool,
    inner: OnceLock<Weak<Inner<Clumsy>>>,
}

struct Clumsy(Arc<Probe>);

struct LetsGo(Arc<Probe>);

impl Drop for LetsGo {
    fn drop(&mut self) {
        self.0.let_go.store(true, SeqCst);
    }
}

impl Program for Clumsy {
    async fn step(&self, step: StepRun) -> StepEnd {
        let probe = &self.0;
        match step.kind.as_str() {
            "boom" => panic!("no hands"),
            "send" => step.dispatch("again", json!(1)),
            "hang" => {
                let _guard = LetsGo(probe.clone());
                probe.hung.fetch_add(1, SeqCst);
                // It cannot be stopped here.
                std::thread::sleep(Duration::from_millis(300));
                std::future::pending::<()>().await;
            }
            _ => {
                probe
                    .overlapped
                    .fetch_or(!probe.let_go.load(SeqCst), SeqCst);
                probe.said.fetch_add(1, SeqCst);
            }
        }
        StepEnd::ok(Map::new())
    }

    async fn run(&self, command: Command, lines: Option<Lines>) -> io::Result<Answer> {
        if command.script.run == "cannot" {
            return Err(io::Error::other("the shell is missing"));
        }
        run_process(command, lines).await
    }

    fn now(&self) -> u64 {
        let inner = self.0.inner.get().and_then(Weak::upgrade);
        if inner.is_some_and(|inner| inner.engine.try_lock().is_ok()) {
            self.0.unlocked.store(true, SeqCst);
        }
        1_800_000_000_000
    }

    fn record(&self, entry: &Entry) {
        assert!(entry.rule != "bad-note", "it cannot write");
    }
}

fn clumsy(rules: &[&str]) -> (Runner<Clumsy>, Arc<Probe>) {
    let host = ["say", "hang", "boom", "send"]
        .into_iter()
        .fold(Host::new(), |host, kind| host.step(kind, StepKind::new()));
    let probe = Arc::new(Probe::default());
    let runner = Runner::new(Clumsy(probe.clone()));
    let _ = probe.inner.set(Arc::downgrade(runner.inner()));
    for yaml in rules {
        runner.add(Rule::from_yaml(yaml, &host).unwrap_or_else(|e| panic!("{e}")));
    }
    (runner, probe)
}

fn said(probe: &Probe) -> usize {
    probe.said.load(SeqCst)
}

#[tokio::test]
async fn a_step_that_panics_has_failed() {
    let (runner, probe) = clumsy(&[
        "name: x\non: repository_dispatch\nsteps:\n  - uses: boom\n  - uses: say\n    if: failure()\n",
    ]);
    runner.dispatch("go", Value::Null, Vec::new());
    until("the step after it", || said(&probe) == 1).await;
    let log = format!("{:?}", runner.log("x"));
    assert!(log.contains("it panicked: no hands"), "{log}");
}

#[tokio::test]
async fn a_note_that_panics_stops_nothing_else() {
    let (runner, probe) =
        clumsy(&["name: bad-note\non: repository_dispatch\nsteps:\n  - uses: say\n"]);
    let other = runner.clone();
    let sent = std::thread::spawn(move || other.dispatch("go", Value::Null, Vec::new()));
    assert!(sent.join().is_err(), "who called hears of it");
    until("the step", || said(&probe) == 1).await;
    until("the end", || {
        runner.status("bad-note").unwrap().running == 0
    })
    .await;
}

/// The chain goes along: `x` does not wake itself.
#[tokio::test]
async fn a_step_sends_an_event_that_knows_where_it_is_from() {
    let (runner, probe) = clumsy(&[
        "name: x\non: repository_dispatch\nsteps:\n  - uses: send\n",
        "name: y\non: { repository_dispatch: { types: again } }\nsteps:\n  - uses: say\n",
    ]);
    runner.dispatch("go", Value::Null, Vec::new());
    until("the other rule", || said(&probe) == 1).await;
    let whats: Vec<_> = runner.log("x").into_iter().map(|l| l.entry.what).collect();
    assert!(whats.contains(&What::Cycle), "{whats:?}");
    drop(runner);
    until("the program let go", || Arc::strong_count(&probe) == 1).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_step_is_gone_before_the_next_one_starts() {
    let (runner, probe) = clumsy(&[
        "name: x\non: repository_dispatch\nsteps:\n  - uses: hang\n  - uses: say\n    if: cancelled()\n",
    ]);
    runner.dispatch("go", Value::Null, Vec::new());
    until("the first", || probe.hung.load(SeqCst) == 1).await;
    runner.cancel("x", None);
    until("the next", || said(&probe) == 1).await;
    assert!(!probe.overlapped.load(SeqCst));
}

#[tokio::test]
async fn the_time_is_asked_with_the_rules_locked() {
    let (runner, probe) =
        clumsy(&["name: x\non: { schedule: { every: 1h } }\nsteps:\n  - uses: say\n"]);
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(runner);
    assert!(!probe.unlocked.load(SeqCst));
}

#[tokio::test]
async fn why_a_command_could_not_run_is_in_the_log() {
    let (runner, _) =
        clumsy(&["name: x\non: { command: { run: cannot } }\nsteps:\n  - uses: say\n"]);
    until("its log", || !runner.log("x").is_empty()).await;
    let error = "the shell is missing".into();
    assert_eq!(runner.log("x")[0].entry.what, What::SourceFailed { error });
}

#[tokio::test]
async fn a_rule_removed_or_paused_stops_its_poll() {
    let file = File::new("poll");
    let yaml = format!(
        "name: x\non: {{ poll: {{ run: \"{}\", every: 1h }} }}\nsteps:\n  - uses: say\n",
        long(&file.0)
    );
    let stops: [fn(&Runner<Clumsy>); 2] = [
        |runner| assert!(runner.remove("x") && !runner.remove("x")),
        |runner| runner.pause("x"),
    ];
    for stop in stops {
        let _ = std::fs::remove_file(&file.0);
        let (runner, _) = clumsy(&[&yaml]);
        until("its number", || written(&file.0).is_some()).await;
        let pid = written(&file.0).unwrap();
        stop(&runner);
        until("its end", || !alive(&pid)).await;
    }
}

/// Whether it holds the output open or not.
#[tokio::test]
async fn what_a_command_leaves_behind_is_killed() {
    let answer = command("sleep 60 >/dev/null 2>&1 & echo $!").await;
    let pid = answer.unwrap().stdout;
    until("its end", || !alive(&pid)).await;
}

#[tokio::test]
async fn every_line_is_heard_however_slowly() {
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    let lines = Lines::new(move |_| {
        std::thread::sleep(Duration::from_millis(1));
        count.fetch_add(1, SeqCst);
    });
    let mut command = Command::default();
    command.script.run = "seq 3000".into();
    run_process(command, Some(lines)).await.unwrap();
    assert_eq!(heard.load(SeqCst), 3000);
}

#[tokio::test]
async fn the_end_of_a_long_output_is_what_is_kept() {
    let much = "yes | head -c 5000000; echo out; { yes | head -c 5000000; echo why; } >&2; exit 1";
    let answer = command(much).await.unwrap();
    let most = 2 * 1024 * 1024;
    assert!((most - 8..=most).contains(&answer.stdout.len()));
    assert!(answer.stdout.starts_with("y\n"), "no half a line");
    assert!(answer.stdout.ends_with("y\nout\n"));
    let end = end_of(Ok(answer));
    assert_eq!(end.error.as_deref(), Some("exit code 1: why"));
    let line = command("yes | head -c 5000000 | tr -d '\\n'; echo")
        .await
        .unwrap();
    assert_eq!(line.stdout.len(), most, "one line is no reason for none");
}
