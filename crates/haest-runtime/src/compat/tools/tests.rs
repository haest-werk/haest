use super::*;

#[test]
fn words_match_whole_tokens_only() {
    assert!(mentions("use Monitor here", "Monitor"));
    assert!(!mentions("monitoring", "Monitor"));
    assert!(mentions("a `ws` source", "ws"));
    assert!(!mentions("news", "ws"));
    assert!(mentions("set `subagent_type`", "subagent_type"));
}

#[test]
fn ordinary_words_are_not_tool_references() {
    assert!(!mentions_tool("Claude Code can't tell", "Code"));
    assert!(!mentions_tool("Write a bare `@name`", "Write"));
    assert!(mentions_tool("use Monitor with an until-loop", "Monitor"));
    assert!(mentions_tool("use the Grep tool", "Grep"));
    assert!(mentions_tool("hand it to ExitPlanMode", "ExitPlanMode"));
}
