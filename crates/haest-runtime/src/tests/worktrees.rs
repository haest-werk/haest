//! T198: a subagent with `isolation: worktree`, over real git repositories
//! in temporary directories: what each sees and changes, what is left of
//! its worktree, and what a stop, a crash and a resume make of it.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures::stream;
use haest_core::{
    AssistantMessage, ChildEnv, Message, Provider, ProviderEvent, ProviderRequest, ProviderStream,
    ResolvedModel, StopReason, WorkspaceMode,
    caps::SubagentCaps,
    testing::{text_answer, tool_answer},
};
use haest_settings::{BuiltinTools, Settings};
use haest_tools::{
    AgentDirectory, AgentError, AgentMessage, AgentRef, Isolation, MAIN_AGENT, Sender, SpawnInput,
    SpawnOutcome,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::{
    BuildOptions, Resume, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

mod kept;

/// A subagent that runs its task as a Bash command and answers with what it
/// printed. A task `agent: <task>` has an agent of its own do it; one that
/// opens with `hang` waits, while `hangs` says so, to be stopped.
#[derive(Clone, Default)]
struct Does {
    hangs: Arc<AtomicBool>,
}

impl Provider for Does {
    fn id(&self) -> &str {
        "scripted"
    }

    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let answer = match req.messages.last() {
            Some(Message::Tool(result)) => text_answer(&result.content),
            Some(Message::User(task)) => {
                let task = task
                    .content
                    .lines()
                    .find(|line| !line.is_empty() && !line.starts_with('<'));
                let task = task.unwrap_or_default().to_owned();
                if task.starts_with("hang") && self.hangs.load(Ordering::SeqCst) {
                    return stopped(req.cancel.clone());
                }
                let task = task.trim_start_matches("hang; ").to_owned();
                // Each turn's call has an id of its own.
                let id = format!("c{}", req.messages.len());
                if let Some(task) = task.strip_prefix("isolated: ") {
                    let input = json!({
                        "description": "ann", "name": "ann", "prompt": task,
                        "isolation": "worktree"
                    });
                    let answer = tool_answer(&[(&id, "Agent", input)]);
                    return Box::pin(stream::once(async move { ProviderEvent::Done(answer) }));
                }
                match task.strip_prefix("agent: ") {
                    Some(task) => {
                        let input = json!({"description": "help", "prompt": task});
                        tool_answer(&[(&id, "Agent", input)])
                    }
                    None => tool_answer(&[(&id, "Bash", json!({ "command": task }))]),
                }
            }
            _ => text_answer("ok"),
        };
        Box::pin(stream::once(async move { ProviderEvent::Done(answer) }))
    }
}

fn stopped(cancel: CancellationToken) -> ProviderStream {
    Box::pin(stream::once(async move {
        cancel.cancelled().await;
        let mut stopped = AssistantMessage::start("scripted", "m");
        stopped.stop_reason = StopReason::Aborted;
        ProviderEvent::Done(stopped)
    }))
}

/// `git args` in `at`: what it printed.
fn git(at: &Path, args: &[&str]) -> String {
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
    let ran = Command::new("git")
        .args(who)
        .args(args)
        .current_dir(at)
        .output()
        .unwrap();
    assert!(ran.status.success(), "git {args:?}: {ran:?}");
    String::from_utf8(ran.stdout).unwrap().trim().to_owned()
}

/// A project with one commit, and haest's data beside it.
struct Project {
    dir: tempfile::TempDir,
}

impl Project {
    /// A repository whose last commit has `f.txt` and `sub/g.txt`.
    fn new() -> Self {
        let project = Self::plain();
        let repo = project.repo();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "one"]);
        project
    }

    /// The same files, no repository.
    fn plain() -> Self {
        let project = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(project.repo().join("sub")).unwrap();
        std::fs::write(project.repo().join("f.txt"), "base\n").unwrap();
        std::fs::write(project.repo().join("sub/g.txt"), "g\n").unwrap();
        project
    }

    /// Its directory, as git names it (macOS links `/var`).
    fn repo(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join("repo")
    }

    /// haest's worktrees in it.
    fn worktrees(&self) -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(self.repo().join(".haest/worktrees")) else {
            return Vec::new();
        };
        let dirs = dir.map(|entry| entry.unwrap().path());
        dirs.filter(|path| path.is_dir()).collect()
    }

    /// The branches haest made in it.
    fn branches(&self) -> String {
        git(&self.repo(), &["branch", "--list", "haest/*"])
    }

    fn settings(&self) -> Settings {
        let home = self.dir.path();
        Settings {
            approvals: false,
            agents: true,
            model_spec: "scripted:m".into(),
            workspace: WorkspaceMode::Real,
            tools: BuiltinTools {
                bash: true,
                ..BuiltinTools::NONE
            },
            subagents: SubagentCaps {
                isolation: true,
                ..SubagentCaps::default()
            },
            data_dir: home.join("data"),
            ..Settings::bare(self.repo(), home)
        }
    }

    async fn haest(&self) -> Haest {
        Haest::of(self.settings(), Resume::New).await
    }
}

/// A conversation, whose subagents [`Does`] plays.
struct Haest {
    rt: Runtime<Arc<Recorded>>,
    ui: Arc<Recorded>,
    model: Does,
}

impl Haest {
    async fn of(settings: Settings, resume: Resume) -> Self {
        Self::with(Does::default(), settings, resume).await
    }

    async fn with(model: Does, settings: Settings, resume: Resume) -> Self {
        let path = std::env::var("PATH").unwrap();
        let world = World::disk(ChildEnv::new([("PATH", path)]));
        let ui = Arc::new(Recorded::default());
        let plays = model.clone();
        let resolve = move |_: &str| Ok(ResolvedModel::new(plays.clone(), "m"));
        let inputs = RuntimeInputs::new(settings, world).with_models(resolve);
        let opts = BuildOptions {
            resume,
            ..BuildOptions::default()
        };
        let rt = build(inputs, ui.clone(), Deny, opts).await.unwrap();
        Self { rt, ui, model }
    }

    /// The subagent `name` does `task` in a worktree of its own.
    async fn alone(&self, name: &str, task: &str) -> Result<SpawnOutcome, AgentError> {
        let input = asks(name, task).with_isolation(Isolation::Worktree);
        self.spawn(input).await
    }

    async fn spawn(&self, input: SpawnInput) -> Result<SpawnOutcome, AgentError> {
        let (main, turn) = (AgentRef::main(), CancellationToken::new());
        self.rt.subagents().spawn(&main, input, &turn).await
    }

    /// Main has `name` do `task` next: its answer.
    async fn again(&mut self, name: &str, task: &str) -> String {
        let main = Sender::Agent(MAIN_AGENT.into());
        // On the first line, which is what the model does.
        let message = AgentMessage::new(main, name, format!("\n{task}")).with_wake_up(true);
        self.rt.subagents().deliver(message).unwrap();
        assert!(self.rt.subagents().settled(Duration::from_secs(30)).await);
        let input = self.rt.next_agent_turn().expect("its answer");
        format!("{input:?}")
    }
}

fn asks(name: &str, task: &str) -> SpawnInput {
    SpawnInput::new(task).with_description(name).with_name(name)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_edit_one_file_at_once_and_neither_sees_the_others_edit() {
    let project = Project::new();
    let haest = project.haest().await;
    let edit = |name: &'static str| {
        let task = format!("echo {name} >> f.txt; cat f.txt");
        let haest = &haest;
        async move { haest.alone(name, &task).await.unwrap() }
    };
    let (a, b) = tokio::join!(edit("ann"), edit("bob"));
    assert!(a.text.starts_with("base\nann\n"), "{}", a.text);
    assert!(b.text.starts_with("base\nbob\n"), "{}", b.text);
    let theirs = std::fs::read_to_string(project.repo().join("f.txt")).unwrap();
    assert_eq!(theirs, "base\n");
    // Git has nothing to say of them in the main checkout.
    assert_eq!(git(&project.repo(), &["status", "--porcelain"]), "");

    // Each is kept, and its answer says where, by path and branch.
    let left = a.left.unwrap();
    let branch = format!("haest/{}", left.file_name().unwrap().display());
    let said = format!("which is kept: {}, branch {branch}", left.display());
    assert!(a.text.contains(&said), "{}", a.text);
    assert!(
        a.text.contains("changes that are not committed"),
        "{}",
        a.text
    );
    assert_eq!(project.worktrees().len(), 2);
    // It is the human's now: what the answer says removes it does.
    git(
        &project.repo(),
        &["worktree", "remove", "--force", &left.display().to_string()],
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_changed_nothing_leaves_no_worktree_and_no_branch() {
    let project = Project::new();
    let haest = project.haest().await;
    let out = haest.alone("ann", "git branch --show-current; pwd").await;
    let out = out.unwrap();
    let mut said = out.text.lines();
    assert!(said.next().unwrap().starts_with("haest/"), "{}", out.text);
    assert!(said.next().unwrap().contains(".haest/worktrees/"));
    assert_eq!((said.next(), out.left), (None, None));
    assert_eq!(project.worktrees(), [] as [PathBuf; 0]);
    assert_eq!(project.branches(), "");
    assert_eq!(haest.ui.warnings(), [] as [String; 0]);
}

/// A commit is work too, until another branch has it.
#[tokio::test(flavor = "multi_thread")]
async fn one_that_committed_is_kept_unless_another_branch_has_it() {
    let project = Project::new();
    let haest = project.haest().await;
    let commit = "echo x > new.txt; git add .; git -c user.name=t -c user.email=t@example.com commit -qm two";
    let out = haest.alone("ann", commit).await.unwrap();
    assert!(
        out.text.contains("it has commits of its own)"),
        "{}",
        out.text
    );
    assert_eq!(project.worktrees(), [out.left.unwrap()]);

    let taken = format!("{commit}; git branch taken");
    let out = haest.alone("bob", &taken).await.unwrap();
    assert_eq!(out.left, None, "{}", out.text);
    assert_eq!(project.worktrees().len(), 1);
    assert_eq!(git(&project.repo(), &["show", "taken:new.txt"]), "x");
}

#[tokio::test(flavor = "multi_thread")]
async fn it_is_refused_with_the_reason_where_none_can_be_made() {
    let project = Project::plain();
    let why = project.haest().await.alone("ann", "pwd").await;
    let why = why.unwrap_err().to_string();
    assert!(why.contains("needs a git repository"), "{why}");

    let project = Project::new();
    let sandboxed = Settings {
        workspace: WorkspaceMode::Sandbox,
        ..project.settings()
    };
    let haest = Haest::of(sandboxed, Resume::New).await;
    let why = haest.alone("ann", "pwd").await.unwrap_err().to_string();
    assert!(why.contains("`workspace = real`"), "{why}");
    let offers = |haest: &Haest| {
        let tools = haest.rt.subagents().tools_for(&AgentRef::main());
        !tools[0].parameters()["properties"]["isolation"].is_null()
    };
    assert!(!offers(&haest), "a sandbox has none to offer");
    assert!(offers(&project.haest().await));
}

/// It starts where the conversation is, in its own copy.
#[tokio::test(flavor = "multi_thread")]
async fn it_works_in_the_same_subdirectory() {
    let project = Project::new();
    let settings = Settings {
        cwd: project.repo().join("sub"),
        ..project.settings()
    };
    let haest = Haest::of(settings, Resume::New).await;
    let out = haest.alone("ann", "pwd; cat g.txt").await.unwrap();
    let (at, read) = out.text.split_once('\n').unwrap();
    assert!(
        at.contains("/repo/.haest/worktrees/") && at.ends_with("-ann/sub"),
        "{at}"
    );
    assert_eq!(read.trim(), "g");
}
