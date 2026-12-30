//! `compat = "claude-code"` on a real conversation: the settings' enabled
//! tools become Claude's surface, with Claude's deferred split, and no
//! haest-only tool rides along.

use haest_core::{
    ChildEnv, KeySourceRef, WorkspaceMode, deferred_tools::DeferMode, provider::WebSearchEngine,
};
use haest_settings::{BuiltinTools, CompatMode, Settings};

use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

fn keys() -> KeySourceRef {
    KeySourceRef::new(|name: &str| {
        matches!(name, "OPENROUTER_API_KEY" | "EXA_API_KEY").then(|| "k".to_string())
    })
}

fn settings(dir: &std::path::Path) -> Settings {
    Settings {
        compat: CompatMode::ClaudeCode,
        workspace: WorkspaceMode::Real,
        approvals: false,
        tools: BuiltinTools {
            read: true,
            write: true,
            edit: true,
            bash: true,
            grep: true,
            glob: true,
            web_fetch: true,
            ..BuiltinTools::NONE
        },
        agents: true,
        monitor: true,
        loops: true,
        web_search: Some(WebSearchEngine::Exa),
        deferred_tools: DeferMode::Grow,
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    }
}

async fn runtime(settings: Settings) -> Runtime<Recorded> {
    let path = std::env::var("PATH").unwrap_or_default();
    let world = World::disk(ChildEnv::new([("PATH", path)]));
    let inputs = RuntimeInputs::new(settings, world).with_keys(keys());
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

#[tokio::test]
async fn a_compat_conversation_advertises_claudes_surface_and_only_that() {
    let dir = tempfile::tempdir().unwrap();
    let rt = runtime(settings(dir.path())).await;

    let advertised = rt.agent().deps().tools().tools();
    let names: Vec<&str> = advertised.iter().map(|t| t.name()).collect();
    let callable = rt.agent().deps().tools().callable();
    let all: Vec<&str> = callable.iter().map(|t| t.name()).collect();
    assert_eq!(
        names,
        [
            "Agent",
            "Bash",
            "Edit",
            "Glob",
            "Grep",
            "Read",
            "ScheduleWakeup",
            "ToolSearch",
            "Write",
        ]
    );
    for name in [
        "CronCreate",
        "CronDelete",
        "CronList",
        "Monitor",
        "SendMessage",
        "TaskStop",
        "WebFetch",
        "WebSearch",
    ] {
        assert!(all.contains(&name), "{name} is callable: {all:?}");
        assert!(!names.contains(&name), "{name} waits for ToolSearch");
    }
    for name in [
        "TaskCreate",
        "TaskUpdate",
        "TaskList",
        "TaskGet",
        "Code",
        "GenerateImage",
        "AutomationCreate",
        "Wait",
        "StopCode",
    ] {
        assert!(!all.contains(&name), "{name} is haest-only: {all:?}");
    }
    let search = advertised.get("ToolSearch").unwrap();
    assert!(
        search
            .description()
            .starts_with("Fetches full schema definitions for deferred tools"),
        "{}",
        search.description()
    );
    // The deferred names moved out of ToolSearch's description into the
    // system-role environment message, as Claude does.
    let shape = rt.agent().deps().system_prompt().request_shape(None).await;
    let env = shape.extra_messages[0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(env.contains("Monitor"), "{env}");
    assert!(env.contains("WebFetch"), "{env}");
    let bash = advertised.get("Bash").unwrap();
    assert!(
        bash.description().contains("Monitor"),
        "{}",
        bash.description()
    );
    let send = callable.get("SendMessage").unwrap();
    assert!(send.description().contains("ListAgents"));
    let bash_params = callable.get("Bash").unwrap().parameters();
    assert!(
        bash_params["properties"]
            .get("dangerouslyDisableSandbox")
            .is_none()
    );
    let grep_params = callable.get("Grep").unwrap().parameters();
    assert!(grep_params["properties"].get("offset").is_some());
    assert!(grep_params["properties"].get("-n").is_none());
    let search_params = callable.get("WebSearch").unwrap().parameters();
    assert!(search_params["properties"].get("allowed_domains").is_some());
    assert!(search_params["properties"].get("blocked_domains").is_some());
    let send_params = send.parameters();
    assert!(send_params["properties"].get("summary").is_none());
    assert!(send_params["properties"].get("notify_when_idle").is_none());
    assert!(send_params["properties"].get("wake_up").is_none());
    let monitor_params = callable.get("Monitor").unwrap().parameters();
    assert!(monitor_params["properties"].get("ws").is_none());
    let wake = callable.get("ScheduleWakeup").unwrap();
    assert!(wake.description().contains("autonomous-loop"));
    let cron = callable.get("CronCreate").unwrap();
    assert!(cron.description().contains("scheduled_tasks.json"));
    let prompt = rt.agent().deps().system_prompt().system_prompt().await;
    assert!(prompt.starts_with("You are Claude Code, Anthropic's official CLI for Claude."));
    assert!(prompt.contains("# Environment\n- Working directory:"));
    assert!(!prompt.contains("invoke it via Skill"));
    assert!(!prompt.contains("persistent file-based memory"));
    assert!(!prompt.contains("You are haest"));
}

#[tokio::test]
async fn an_unsupported_starting_model_keeps_haests_own_shape() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.model_spec = "openrouter:anthropic/claude-opus-5.5".into();
    settings.tools.tasks = true;
    let rt = runtime(settings).await;

    let prompt = rt.agent().deps().system_prompt().system_prompt().await;
    assert!(!prompt.starts_with("You are Claude Code"), "{prompt}");
    let callable = rt.agent().deps().tools().callable();
    assert!(callable.contains("TaskCreate"));
    assert!(callable.contains("Read"));
}

#[tokio::test]
async fn compat_keeps_one_shape_after_a_model_switch() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = runtime(settings(dir.path())).await;
    rt.set_model_spec("openrouter:anthropic/claude-opus-5.5")
        .unwrap();

    let prompt = rt.agent().deps().system_prompt().system_prompt().await;
    assert!(prompt.starts_with("You are Claude Code, Anthropic's official CLI for Claude."));
    let advertised = rt.agent().deps().tools().tools();
    let names: Vec<&str> = advertised.iter().map(|t| t.name()).collect();
    assert!(names.contains(&"Bash"));
    assert!(!names.contains(&"TaskCreate"));
}

#[tokio::test]
async fn deferred_tools_off_advertises_every_compat_tool_and_no_toolsearch() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.deferred_tools = DeferMode::Off;
    let rt = runtime(settings).await;
    let tools = rt.agent().deps().tools().tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    assert_eq!(
        names,
        [
            "Agent",
            "Bash",
            "CronCreate",
            "CronDelete",
            "CronList",
            "Edit",
            "Glob",
            "Grep",
            "Monitor",
            "Read",
            "ScheduleWakeup",
            "SendMessage",
            "TaskStop",
            "WebFetch",
            "WebSearch",
            "Write",
        ]
    );
    assert!(!names.contains(&"ToolSearch"));
    assert!(!names.contains(&"TaskCreate"));
}
