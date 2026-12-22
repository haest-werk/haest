//! How long a worktree is kept: for the agents and the jobs in it, over a
//! resume and a restart, and after a crash.

use super::*;

/// What an agent of an agent changes, it changes there.
#[tokio::test(flavor = "multi_thread")]
async fn the_agents_it_starts_work_in_its_worktree() {
    let project = Project::new();
    let haest = project.haest().await;
    let out = haest.alone("ann", "agent: echo helped >> f.txt; pwd").await;
    let out = out.unwrap();
    let left = out.left.unwrap();
    assert!(
        out.text.starts_with(&left.display().to_string()),
        "{}",
        out.text
    );
    // Told once, by the last one there: the helper's starter shares it.
    assert_eq!(out.text.matches("which is kept").count(), 1, "{}", out.text);
    assert_eq!(project.worktrees(), std::slice::from_ref(&left));
    let read = |dir: &Path| std::fs::read_to_string(dir.join("f.txt")).unwrap();
    assert_eq!(read(&left), "base\nhelped\n");
    assert_eq!(read(&project.repo()), "base\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_one_goes_on_in_its_worktree() {
    let project = Project::new();
    let mut haest = project.haest().await;
    let left = haest.alone("ann", "echo x > new.txt").await.unwrap().left;
    let left = left.unwrap();
    let said = haest.again("ann", "cat new.txt; pwd").await;
    assert!(said.contains(&format!("x\\n{}", left.display())), "{said}");

    // Removed since, for it had changed nothing: made again.
    haest.alone("bob", "true").await.unwrap();
    assert_eq!(project.worktrees(), [left]);
    let said = haest.again("bob", "pwd").await;
    assert!(said.contains("-bob"), "{said}");
    assert_eq!(project.worktrees().len(), 1, "and removed again");
}

/// A job it started in the background still has its directory.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_runs_in_it_keeps_it() {
    let project = Project::new();
    let haest = project.haest().await;
    let left = haest.alone("ann", "true").await.unwrap().left;
    assert_eq!(left, None);
    let jobs = haest.rt.jobs().unwrap().clone();
    let ws = haest.rt.agent().deps().shared().workspace().clone();
    let (start, turn) = (jobs.clone(), CancellationToken::new());
    // As Bash starts one, once the agent's directory is there.
    let begin = async {
        let at = loop {
            if let Some(at) = project.worktrees().pop() {
                break at;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        let ctx = haest_core::ToolContext::new(at.clone(), ws);
        start
            .start(haest_tools::NewJob::new("sleep 60"), &ctx)
            .unwrap();
        at
    };
    let input = asks("bob", "sleep 1").with_isolation(Isolation::Worktree);
    let main = AgentRef::main();
    let (out, at) = tokio::join!(haest.rt.subagents().spawn(&main, input, &turn), begin);
    let out = out.unwrap();
    assert!(
        out.text.contains("a background job still runs in it"),
        "{}",
        out.text
    );
    assert_eq!(project.worktrees(), [at]);
    jobs.kill_all();
}

/// What a haest that died left locked is cleared up by the next one: what
/// holds nothing goes, and the human hears of what holds something.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_crash_left_is_cleared_up_and_told() {
    let project = Project::new();
    let repo = project.repo();
    let mut gone = Command::new("true").spawn().unwrap();
    let process = gone.id();
    gone.wait().unwrap();
    let leave = |name: &str, reason: &str| {
        let (at, branch) = (format!(".haest/worktrees/{name}"), format!("haest/{name}"));
        git(&repo, &["worktree", "add", "-q", "-b", &branch, &at]);
        git(&repo, &["worktree", "lock", "--reason", reason, &at]);
        repo.join(at)
    };
    let dead = format!("haest, process {process}");
    leave("s-clean", &dead);
    let dirty = leave("s-dirty", &dead);
    std::fs::write(dirty.join("new.txt"), "x").unwrap();
    // This test's own process lives, as another haest's would.
    let used = leave("s-used", &format!("haest, process {}", std::process::id()));

    let haest = project.haest().await;
    haest.alone("ann", "true").await.unwrap();
    let mut there = project.worktrees();
    there.sort();
    assert_eq!(there, [dirty.clone(), used]);
    let [warned] = haest.ui.warnings().try_into().unwrap();
    assert!(warned.contains(&dirty.display().to_string()), "{warned}");
    assert!(warned.contains("not committed"), "{warned}");

    // Once: from then on it is the human's.
    haest.alone("bob", "true").await.unwrap();
    assert_eq!(haest.ui.warnings().len(), 1);
}

/// A stop leaves none behind either.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_is_stopped_is_cleared_up_after() {
    let project = Project::new();
    let haest = project.haest().await;
    haest.model.hangs.store(true, Ordering::SeqCst);
    let stop = async {
        while project.worktrees().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(haest.rt.subagents().stop("ann"));
    };
    let (out, ()) = tokio::join!(haest.alone("ann", "hang"), stop);
    assert_eq!(out.unwrap().left, None);
    assert_eq!(project.worktrees(), [] as [PathBuf; 0]);
}

/// A durable turn's: suspended with haest, it goes on where it was.
#[cfg(feature = "durable")]
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_one_goes_on_in_its_worktree_after_a_restart() {
    let project = Project::new();
    let settings = || Settings {
        durable: true,
        ..project.settings()
    };
    let model = Does::default();
    model.hangs.store(true, Ordering::SeqCst);
    let mut first = Haest::with(model, settings(), Resume::New).await;
    let id = first.rt.session_id();
    let control = first.rt.agent().control();
    let mut sink = |_: haest_core::LoopEvent| {};
    let turn = first
        .rt
        .human_turn("isolated: hang; cat new.txt; pwd", &mut sink);
    let at = {
        let suspend = async {
            loop {
                if let Some(at) = project.worktrees().pop()
                    && at.join("f.txt").exists()
                {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    std::fs::write(at.join("new.txt"), "mine\n").unwrap();
                    control.suspend();
                    return at;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::join!(turn, suspend).1
    };
    first.rt.shut_down().await;
    drop(first);
    assert_eq!(
        project.worktrees(),
        std::slice::from_ref(&at),
        "it waits for its agent"
    );

    let mut second = Haest::of(settings(), Resume::Id(id)).await;
    let input = second.rt.next_agent_turn().expect("the turn goes on");
    let _ = second
        .rt
        .run(input, &mut |_: haest_core::LoopEvent| {})
        .await;
    let history = second.rt.agent().history();
    let said = format!("{history:?}");
    assert!(said.contains(&format!("mine\\n{}", at.display())), "{said}");
    assert_eq!(project.worktrees(), [at]);
}
