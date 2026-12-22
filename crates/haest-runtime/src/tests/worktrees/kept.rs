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
    // Once it has ended, the next one clears up after it.
    jobs.kill_all();
    while !jobs.running().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    haest.alone("cat", "true").await.unwrap();
    assert_eq!(project.worktrees(), [] as [PathBuf; 0]);
}

/// What a haest that died left is cleared up by the next one: what holds
/// nothing goes, and the human hears of what holds something.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_crash_left_is_cleared_up_and_told() {
    let project = Project::new();
    let repo = project.repo();
    let leave = |name: &str| {
        let (at, branch) = (format!(".haest/worktrees/{name}"), format!("haest/{name}"));
        git(&repo, &["worktree", "add", "-q", "-b", &branch, &at]);
        git(&repo, &["worktree", "lock", &at]);
        repo.join(at)
    };
    let lock = |name: &str| {
        let path = repo.join(format!(".haest/worktrees/{name}.lock"));
        std::fs::File::create(path).unwrap()
    };
    leave("s-clean");
    lock("s-clean");
    let dirty = leave("s-dirty");
    lock("s-dirty");
    std::fs::write(dirty.join("new.txt"), "x").unwrap();
    // Another haest works in this one, and this one is the human's.
    let used = leave("s-used");
    let held = lock("s-used");
    held.lock().unwrap();
    let theirs = leave("s-yours");
    // Killed before git made it.
    lock("s-never");

    let haest = project.haest().await;
    haest.alone("ann", "true").await.unwrap();
    let mut there = project.worktrees();
    there.sort();
    assert_eq!(there, [dirty.clone(), used, theirs]);
    let [warned] = haest.ui.warnings().try_into().unwrap();
    assert!(warned.contains(&dirty.display().to_string()), "{warned}");
    assert!(warned.contains("not committed"), "{warned}");
    let locks = |entry: std::fs::DirEntry| entry.file_name().into_string().unwrap();
    let dir = std::fs::read_dir(repo.join(".haest/worktrees")).unwrap();
    let mut locks: Vec<_> = dir.map(|entry| locks(entry.unwrap())).collect();
    locks.retain(|name| name.strip_suffix(".lock").is_some());
    assert_eq!(locks, ["s-used.lock"]);

    // Once: from then on it is the human's.
    haest.alone("bob", "true").await.unwrap();
    assert_eq!(haest.ui.warnings().len(), 1);
}

/// haest may run in a worktree of the human's, which goes with all in it:
/// what a subagent left is not in there.
#[tokio::test(flavor = "multi_thread")]
async fn it_outlives_the_worktree_haest_ran_in() {
    let project = Project::new();
    let repo = project.repo();
    let outer = repo.with_file_name("outer");
    let at = outer.display().to_string();
    git(&repo, &["worktree", "add", "-q", "-b", "outer", &at]);
    std::fs::write(outer.join("only.txt"), "outer\n").unwrap();
    git(&outer, &["add", "."]);
    git(&outer, &["commit", "-q", "-m", "two"]);
    let settings = Settings {
        cwd: outer.clone(),
        ..project.settings()
    };
    let haest = Haest::of(settings, Resume::New).await;
    let out = haest.alone("ann", "cat only.txt; echo x > new.txt").await;
    let out = out.unwrap();
    // From the commit of where haest runs.
    assert!(out.text.starts_with("outer"), "{}", out.text);
    git(&repo, &["worktree", "remove", &at]);
    let left = out.left.unwrap();
    assert_eq!(
        std::fs::read_to_string(left.join("new.txt")).unwrap(),
        "x\n"
    );
}

/// A submodule's main worktree is its git directory: an agent's own agent
/// has a worktree beside its starter's there too, which goes alone.
#[tokio::test(flavor = "multi_thread")]
async fn in_a_submodule_none_is_inside_another() {
    let project = Project::new();
    let outer = project.repo().with_file_name("outer");
    std::fs::create_dir(&outer).unwrap();
    git(&outer, &["init", "-q", "-b", "main"]);
    let from = project.repo().display().to_string();
    let add = [
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "--quiet",
        "add",
        &from,
        "sub",
    ];
    git(&outer, &add);
    let settings = Settings {
        cwd: outer.join("sub"),
        ..project.settings()
    };
    let haest = Haest::of(settings, Resume::New).await;
    let out = haest.alone("one", "isolated: echo x > new.txt; pwd").await;
    let out = out.unwrap();
    assert_eq!(out.left, None, "{}", out.text);
    let left = Path::new(out.text.lines().next().unwrap());
    assert!(!left.display().to_string().contains("-one"), "{left:?}");
    assert_eq!(
        std::fs::read_to_string(left.join("new.txt")).unwrap(),
        "x\n"
    );
}

/// Status says nothing of a worktree in a directory git ignores.
#[tokio::test(flavor = "multi_thread")]
async fn one_with_a_worktree_of_the_agents_own_inside_is_kept() {
    let project = Project::new();
    let info = project.repo().join(".git/info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("exclude"), "mine/\n").unwrap();
    let haest = project.haest().await;
    let task = "git worktree add -q mine/feat -b feat; echo x > mine/feat/new.txt";
    let out = haest.alone("ann", task).await.unwrap();
    assert!(out.text.contains("another git worktree"), "{}", out.text);
    assert!(out.left.unwrap().join("mine/feat/new.txt").exists());
}

/// A worktree of the human's whose disk is not there now is not forgotten
/// when an agent's is made again.
#[tokio::test(flavor = "multi_thread")]
async fn a_resume_leaves_the_humans_worktrees_alone() {
    let project = Project::new();
    let repo = project.repo();
    let disk = repo.with_file_name("disk");
    git(&repo, &["worktree", "add", "-q", "-b", "theirs", "../disk"]);
    let mut haest = project.haest().await;
    haest.alone("ann", "true").await.unwrap();
    std::fs::rename(&disk, repo.with_file_name("unplugged")).unwrap();
    let said = haest.again("ann", "pwd").await;
    assert!(said.contains("-ann"), "{said}");
    std::fs::rename(repo.with_file_name("unplugged"), &disk).unwrap();
    assert_eq!(git(&disk, &["branch", "--show-current"]), "theirs");
}

/// Git fails to make one: what was there before stays.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_cannot_be_made_costs_no_branch_there_was() {
    let project = Project::new();
    let repo = project.repo();
    let mut haest = project.haest().await;
    let commit = "git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m two";
    let left = haest.alone("ann", commit).await.unwrap().left.unwrap();
    git(&repo, &["worktree", "remove", &left.display().to_string()]);
    let branch = project.branches();

    // Git makes the worktree, then says it failed.
    let hook = repo.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&hook, mode).unwrap();
    let why = haest.alone("bob", "pwd").await.unwrap_err().to_string();
    assert!(why.contains("git made no worktree"), "{why}");
    let said = haest.again("ann", "pwd").await;
    assert!(said.contains("could not be made again"), "{said}");
    assert_eq!(project.branches(), branch);
    assert_eq!(project.worktrees(), [] as [PathBuf; 0]);
}

/// An agent that started from another's commits has none of its own, and the
/// other's count although a branch of that agent has them.
#[tokio::test(flavor = "multi_thread")]
async fn commits_are_told_by_the_one_that_made_them() {
    let project = Project::new();
    let mut haest = project.haest().await;
    // Another agent's branch has it too, for as long as that is there.
    let commit = "git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m two; git branch haest/other";
    let left = haest.alone("one", commit).await.unwrap().left;
    let left = left.expect("its commit is only on branches of agents");
    let said = haest.again("one", "isolated: git log --format=%s").await;
    assert!(said.contains("two\\none"), "{said}");
    assert_eq!(said.matches("which is kept").count(), 1, "{said}");
    assert_eq!(project.worktrees(), [left]);
}

/// A rebase that stopped may hold changes git's status does not name.
#[tokio::test(flavor = "multi_thread")]
async fn one_in_the_middle_of_a_rebase_is_kept() {
    let project = Project::new();
    let haest = project.haest().await;
    let rebase = "GIT_SEQUENCE_EDITOR='echo break >' git -c user.name=t -c user.email=t@example.com rebase -q -i --root; git status --porcelain";
    let out = haest.alone("ann", rebase).await.unwrap();
    assert!(out.text.contains("a rebase, a merge"), "{}", out.text);
    assert!(out.left.is_some());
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
