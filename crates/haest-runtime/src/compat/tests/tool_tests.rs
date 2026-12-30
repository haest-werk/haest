use super::*;

#[test]
fn the_tool_surface_is_the_intersection_in_claude_order_without_noop_fields() {
    let tools = Tools::from_iter([
        fake("Write", props(&["file_path", "content"])),
        fake(
            "Bash",
            props(&["command", "description", "timeout", "run_in_background"]),
        ),
        fake("Read", props(&["file_path", "offset", "limit"])),
        fake(
            "Agent",
            props(&[
                "description",
                "prompt",
                "name",
                "model",
                "run_in_background",
                "subagent_type",
                "omit_context",
                "isolation",
            ]),
        ),
        fake("SendMessage", props(&["to", "message", "wake_up"])),
        fake("Monitor", {
            let mut p = props(&["command", "description", "timeout_ms"]);
            p["required"] = json!(["command", "description"]);
            p
        }),
        fake("Grep", props(&["pattern", "path", "head_limit"])),
        fake("WebSearch", props(&["query"])),
        fake("TaskCreate", props(&["subject"])),
        fake("Code", props(&["code"])),
        fake("ExitPlanMode", props(&["plan"])),
        fake("mcp__docs__search", props(&["query"])),
    ]);
    let compat = tools::apply(tools);
    assert_eq!(
        names(&compat),
        [
            "Agent",
            "Bash",
            "Grep",
            "Monitor",
            "Read",
            "SendMessage",
            "WebSearch",
            "Write",
            "ExitPlanMode",
            "mcp__docs__search",
        ]
    );
    // Haest-only tools stay out; host/mod tools pass through as themselves.
    assert!(!compat.contains("TaskCreate"));
    assert!(!compat.contains("Code"));
    assert_eq!(
        compat.get("ExitPlanMode").unwrap().description(),
        "haest's own"
    );
    assert_eq!(
        compat.get("mcp__docs__search").unwrap().description(),
        "haest's own"
    );
    let parameters = |name: &str| compat.get(name).unwrap().parameters();
    let bash = parameters("Bash");
    assert!(
        bash["properties"]
            .get("dangerouslyDisableSandbox")
            .is_none()
    );
    assert!(bash["properties"].get("run_in_background").is_some());
    let agent = parameters("Agent");
    assert!(agent["properties"].get("effort").is_none());
    assert!(agent["properties"].get("name").is_none());
    assert!(agent["properties"].get("subagent_type").is_some());
    assert!(agent["properties"].get("isolation").is_some());
    assert!(agent["properties"].get("run_in_background").is_some());
    let send = parameters("SendMessage");
    assert!(send["properties"].get("summary").is_none());
    assert!(send["properties"].get("notify_when_idle").is_none());
    assert!(send["properties"].get("wake_up").is_none());
    assert_eq!(send["required"], json!(["to", "message"]));
    let monitor = parameters("Monitor");
    assert!(monitor["properties"].get("ws").is_none());
    assert!(
        monitor["required"]
            .as_array()
            .unwrap()
            .contains(&json!("command"))
    );
    let grep = parameters("Grep");
    assert!(grep["properties"].get("offset").is_some());
    assert!(grep["properties"].get("-n").is_none());
    let search = parameters("WebSearch");
    assert!(search["properties"].get("allowed_domains").is_some());
    assert!(search["properties"].get("blocked_domains").is_some());
}

#[test]
fn descriptions_are_claudes_verbatim() {
    let tools = Tools::from_iter([
        fake("Agent", props(&["description", "prompt", "model"])),
        fake("SendMessage", props(&["to", "message", "wake_up"])),
        fake("Monitor", props(&["command", "description", "timeout_ms"])),
        fake("Bash", props(&["command", "description", "timeout"])),
    ]);
    let compat = tools::apply(tools);
    for name in ["Agent", "Monitor", "SendMessage", "Bash"] {
        let spec = super::super::snapshot()
            .tools
            .iter()
            .find(|spec| spec.name == name)
            .unwrap();
        assert_eq!(compat.get(name).unwrap().description(), spec.description);
    }
    // The description is Claude's, even where the executable schema is
    // narrower. The schema, not the prose, is what a call is checked against.
    assert!(
        compat
            .get("Agent")
            .unwrap()
            .description()
            .contains("subagent_type")
    );
    assert!(
        compat
            .get("Bash")
            .unwrap()
            .description()
            .contains("attribution lines")
    );
}

/// An Agent tool that only accepts Claude's background default.
#[derive(Debug)]
struct BackgroundOnly;

#[async_trait]
impl Tool for BackgroundOnly {
    fn name(&self) -> &str {
        "Agent"
    }
    fn description(&self) -> String {
        "agent".into()
    }
    fn parameters(&self) -> Value {
        props(&["description", "prompt", "run_in_background"])
    }
    fn kind(&self) -> &str {
        "agent.test"
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        match input.get("run_in_background").and_then(Value::as_bool) {
            Some(true) => Ok(ToolOutput::text("background")),
            _ => Err(ToolError::Input("not background".into())),
        }
    }
}

#[tokio::test]
async fn compat_agents_default_to_the_background() {
    let compat = tools::apply(Tools::from_iter([ToolRef::new(BackgroundOnly)]));
    let out = compat
        .get("Agent")
        .unwrap()
        .execute(
            JsonMap::new(),
            &ToolContext::new("/", haest_core::ShutWorkspace),
        )
        .await
        .unwrap();
    assert_eq!(out.content, "background");
}

#[test]
fn descriptions_keep_tool_references_verbatim() {
    let tools = Tools::from_iter([fake(
        "Bash",
        props(&["command", "description", "timeout", "run_in_background"]),
    )]);
    let compat = tools::apply(tools);
    let spec = super::super::snapshot()
        .tools
        .iter()
        .find(|spec| spec.name == "Bash")
        .unwrap();
    let bash = compat.get("Bash").unwrap().description();
    assert_eq!(bash, spec.description);
    // No Write and no Monitor in this conversation, but Claude's description
    // is the contract the compat surface mirrors.
    assert!(bash.contains("Write a bare `@name`"), "{bash}");
    assert!(bash.contains("use Monitor"), "{bash}");
    assert!(bash.contains("attribution lines"), "{bash}");
}

#[test]
fn untouched_descriptions_keep_their_blank_lines() {
    let tools = Tools::from_iter([
        fake("Bash", props(&["command"])),
        fake("WebFetch", props(&["url", "prompt", "offset"])),
    ]);
    let compat = tools::apply(tools);
    let spec = super::super::snapshot()
        .tools
        .iter()
        .find(|spec| spec.name == "WebFetch")
        .unwrap();
    assert_eq!(
        compat.get("WebFetch").unwrap().description(),
        spec.description
    );
}

#[test]
fn agent_enums_follow_the_actual_tool_but_descriptions_are_claude() {
    let actual = json!({
        "type": "object",
        "properties": {
            "description": {"type": "string"},
            "prompt": {"type": "string"},
            "model": {"type": "string", "description": "provider:model, or an alias"},
            "subagent_type": {"type": "string", "enum": ["explore"], "description": "explore only"},
            "isolation": {"type": "string", "enum": ["worktree"], "description": "worktree only"}
        },
        "required": ["description", "prompt"]
    });
    let compat = tools::apply(Tools::from_iter([fake("Agent", actual)]));
    let agent = compat.get("Agent").unwrap().parameters();
    let spec = super::super::snapshot()
        .tools
        .iter()
        .find(|spec| spec.name == "Agent")
        .unwrap();
    assert!(agent["properties"]["model"].get("enum").is_none());
    assert_eq!(
        agent["properties"]["model"]["description"],
        spec.input_schema["properties"]["model"]["description"]
    );
    assert_eq!(
        agent["properties"]["isolation"]["enum"],
        json!(["worktree"])
    );
    assert_eq!(
        agent["properties"]["isolation"]["description"],
        spec.input_schema["properties"]["isolation"]["description"]
    );
    assert_eq!(
        agent["properties"]["subagent_type"]["enum"],
        json!(["explore"])
    );
    assert_eq!(
        agent["properties"]["subagent_type"]["description"],
        spec.input_schema["properties"]["subagent_type"]["description"]
    );
}
