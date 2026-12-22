//! Automations in a host of your own: the `automations` cargo feature brings
//! the tools and the engine, `Settings::automations` turns them on. The model
//! arms a rule, the rule fires while nobody types, and its prompt is a turn.
//!
//! `cargo run -p haest --example automations --features runtime,automations`
//!
//! The model is scripted, so nothing here calls a provider.

#![expect(
    clippy::print_stdout,
    reason = "an example shows on the terminal what it does"
)]

use std::time::Duration;

use haest::{
    BoxError, ChildEnv, LoopEvent, TurnInput, WorkspaceMode, async_trait,
    core::testing::{ScriptedProvider, text_answer, tool_answer},
    mods::{ApprovalAnswer, ApprovalRequest, Prompter},
    runtime::{AutomationState, BuildOptions, Runtime, RuntimeInputs, Ui, World, build},
    serde_json::json,
    settings::{BuiltinTools, Settings},
};

/// The host's UI: here, lines on the terminal.
struct Lines;

impl Ui for Lines {
    fn info(&self, text: &str) {
        println!("{text}");
    }
    fn warn(&self, text: &str) {
        println!("warning: {text}");
    }
    fn error(&self, text: &str) {
        println!("error: {text}");
    }
    /// Every automation, each time one of them changes.
    fn automations(&self, all: &[AutomationState]) {
        println!("[{} automation(s)]", all.len());
    }
}

/// The host's approvals. A rule's commands are asked about here once, when
/// the rule is made. A real host asks its human here.
struct AllowAll;

#[async_trait]
impl Prompter for AllowAll {
    async fn prompt(&self, request: &ApprovalRequest) -> ApprovalAnswer {
        println!("approved: {}: {}", request.tool_name, request.description);
        ApprovalAnswer::Allow
    }
}

/// One turn; what the model said in it.
async fn turn(rt: &mut Runtime<Lines>, input: TurnInput) -> Result<String, BoxError> {
    let mut answer = String::new();
    let mut sink = |event: LoopEvent| {
        if let LoopEvent::TextDelta { text } = event {
            answer.push_str(&text);
        }
    };
    let end = rt.run(input, &mut sink).await;
    match end.error {
        Some(error) => Err(error.to_string().into()),
        None => Ok(answer),
    }
}

/// The conversation; what the model said in the turn the rule started.
async fn run() -> Result<String, BoxError> {
    let rule = json!({
        "name": "red-ci",
        "on": { "poll": { "run": "echo '{\"ci\": \"red\"}'", "every": "1m" } },
        "if": "event.json.ci == 'red'",
        "steps": [{ "uses": "prompt", "with": { "prompt": "CI is red. Say why." } }],
    });
    let model = ScriptedProvider::new([
        tool_answer(&[("c1", "AutomationCreate", rule)]),
        text_answer("I will tell you when CI goes red."),
        text_answer("CI is red: the linter fails."),
    ]);

    let dir = tempfile::tempdir()?;
    let settings = Settings {
        automations: true,
        // A rule's commands are Bash commands, on the real machine.
        tools: BuiltinTools {
            bash: true,
            ..BuiltinTools::NONE
        },
        workspace: WorkspaceMode::Real,
        data_dir: dir.path().join("data"),
        ..Settings::bare(dir.path(), dir.path())
    };
    let path = std::env::var("PATH")?;
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_models(model.resolver());
    let mut rt = build(inputs, Lines, AllowAll, BuildOptions::default()).await?;

    println!(
        "model: {}",
        turn(&mut rt, "Tell me when CI goes red.".into()).await?
    );

    // Nobody types. What a rule sends waits in the inbox, as a job's end does.
    tokio::time::timeout(Duration::from_secs(30), rt.inbox_mut().wait()).await?;
    let input = rt.next_agent_turn().ok_or("nothing waits")?;
    let answer = turn(&mut rt, input).await?;
    println!("model, woken by the rule: {answer}");
    rt.shut_down().await;
    Ok(answer)
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    run().await.map(drop)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_rule_wakes_the_model() -> Result<(), BoxError> {
    assert_eq!(run().await?, "CI is red: the linter fails.");
    Ok(())
}
