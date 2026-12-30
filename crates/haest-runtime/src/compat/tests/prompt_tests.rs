use super::*;

#[test]
fn the_prompt_is_claude_with_real_haest_sections_and_no_memory() {
    let compat = Compat::new(CompatMode::ClaudeCode, Some(&model("sonnet", 5.5))).unwrap();
    let inputs = PromptInputs {
        identity: None,
        cwd: "/work".into(),
        model_spec: "openrouter:anthropic/claude-sonnet-5.5".into(),
        platform: "darwin".into(),
        date: "2026-12-30".into(),
        git_branch: Some("main".into()),
        tool_names: vec!["Read".into(), "Bash".into()],
        append_system_prompt: Some("HOST APPEND".into()),
        ..Default::default()
    };
    let mut sections = PromptSections::new(&inputs);
    sections.tools = "Tool discipline:\n- Use Read first.".into();
    let text = compat.prompt(&inputs, &sections);
    assert!(text.starts_with(CLAUDE_CODE_IDENTITY));
    assert!(text.contains("\n\n# Harness\n"));
    assert!(text.contains("# Environment\n- Working directory: /work"));
    assert!(text.contains("- Git branch: main"));
    assert!(text.contains("- Tools: Read, Bash"));
    assert!(text.contains("Tool discipline:\n- Use Read first."));
    assert!(!text.contains("invoke it via Skill"));
    assert!(!text.contains("they type `! <command>`"));
    assert!(text.ends_with("HOST APPEND"));
    assert!(!text.contains("persistent file-based memory"));
    assert!(!text.contains("/var/folders"));
    assert!(!text.contains("You are haest"));
    assert!(!text.contains("{{MEMORY_SECTION}}"));
    assert!(!text.contains("{{TOTAL_TOKENS_SECTION}}"));
}

#[test]
fn each_model_keeps_its_own_prompt_tail() {
    let prompt_for = |tier: &str, generation: f64| {
        let compat = Compat::new(CompatMode::ClaudeCode, Some(&model(tier, generation))).unwrap();
        let inputs = PromptInputs {
            cwd: "/w".into(),
            platform: "darwin".into(),
            date: "2026-12-30".into(),
            model_spec: "m".into(),
            ..Default::default()
        };
        compat.prompt(&inputs, &PromptSections::new(&inputs))
    };
    let haiku = prompt_for("haiku", 5.5);
    assert!(!haiku.contains("15000000 tokens left"));
    let sonnet55 = prompt_for("sonnet", 5.5);
    let sonnet56 = prompt_for("sonnet", 5.6);
    assert_ne!(haiku, sonnet55);
    assert_ne!(sonnet55, sonnet56);
    assert_ne!(haiku, sonnet56);
}

#[test]
fn a_host_system_prompt_still_replaces_the_identity() {
    let compat = Compat::new(CompatMode::ClaudeCode, Some(&model("sonnet", 5.5))).unwrap();
    let inputs = PromptInputs {
        identity: Some("CUSTOM IDENTITY".into()),
        cwd: PathBuf::from("/w").display().to_string(),
        platform: "linux".into(),
        date: "2026-12-30".into(),
        model_spec: "m".into(),
        ..Default::default()
    };
    let text = compat.prompt(&inputs, &PromptSections::new(&inputs));
    assert!(text.starts_with("CUSTOM IDENTITY"));
}
