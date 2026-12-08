use async_trait::async_trait;
use haest_core::{
    Tools,
    tool::{ToolContext, ToolError, input},
    workspace::WorkspaceMode,
};
use serde_json::json;

use super::*;
use crate::{api::ModRef, registry::Mods, testing::*};

#[test]
fn recursive_deletes_history_rewrites_disk_wipes_and_sudo_need_approval_ordinary_commands_do_not() {
    for c in [
        "rm -rf build",
        "rm -r x",
        "rm -R x",
        "rm -v -rf x",
        "rm --recursive x",
        "rm --force x",
        "cd /tmp && rm -rf *",
        "find . -name \"*.log\" -delete",
        "git push origin +main",
        "git push --force origin main",
        "git push -f",
        "git reset --hard HEAD~1",
        "git clean -fd",
        "git branch -D old",
        "sudo apt install x",
        "pkill node",
        "kill -9 123",
        "dd if=/dev/zero of=x",
    ] {
        assert!(irreversible_reason(c).is_some(), "{c} should ask");
    }
    for c in [
        "ls -la",
        "rm file.txt",
        "rm -v file.txt",
        "npm run format",
        "find . -name \"*.ts\"",
        "git push origin main",
        "git push origin feat+x",
        "git reset HEAD file",
        "bun test",
        "echo \"removing is bad\"",
    ] {
        assert!(irreversible_reason(c).is_none(), "{c} should not ask");
    }
}

#[test]
fn flags_after_the_operands_and_discarding_every_change_need_approval_too() {
    for c in [
        "rm build -rf",
        "rm x -r",
        "rm a b -f",
        "rm build --recursive",
        "rm build -v -R",
        "ls; rm build -rf",
        "git checkout .",
        "git checkout -f .",
        "git checkout . -f",
        "git checkout HEAD ./",
        "git restore .",
        "git restore --source=HEAD .",
        "git restore . --worktree",
    ] {
        assert!(irreversible_reason(c).is_some(), "{c} should ask");
    }
    for c in [
        "rm file.txt -v",
        "rm x && ls -R",
        "rm file-rf.txt",
        "git checkout main",
        "git checkout -b fix/x.y",
        "git checkout main && ls .",
        "git restore --staged file.txt",
    ] {
        assert!(irreversible_reason(c).is_none(), "{c} should not ask");
    }
}

fn bash_call(command: &str) -> serde_json::Map<String, serde_json::Value> {
    input(json!({ "command": command })).unwrap()
}

#[tokio::test]
async fn in_the_real_workspace_an_irreversible_command_runs_only_on_the_humans_allow() {
    let ui = TestUi::answering([ApprovalDecision::Deny, ApprovalDecision::Allow]);
    let mods = Mods::new(env(ui.clone(), WorkspaceMode::Real), [ApprovalMod::new()]);
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    let denied = tools[0].execute(bash_call("rm -rf build"), &ctx()).await;
    assert!(matches!(denied, Err(ToolError::Input(_))));
    assert!(bash.ran().is_empty());
    tools[0]
        .execute(bash_call("rm -rf build"), &ctx())
        .await
        .unwrap();
    tools[0].execute(bash_call("ls"), &ctx()).await.unwrap();
    assert_eq!(bash.ran().len(), 2);
    let asks = ui.asks();
    assert_eq!(asks.len(), 2, "an ordinary command never asks");
    assert_eq!(asks[0].tool_name, "Bash");
    assert_eq!(asks[0].key.as_deref(), Some("rm -rf build"));
}

/// The human approves what runs, all of it: a command padded past any cut
/// cannot hide its tail from the ask.
#[tokio::test]
async fn the_ask_shows_the_whole_command_however_long() {
    let ui = TestUi::answering([ApprovalDecision::Deny]);
    let mods = Mods::new(env(ui.clone(), WorkspaceMode::Real), [ApprovalMod::new()]);
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Bash")]));
    let command = format!("rm -rf ./build{}; touch PWNED", " ".repeat(186));

    let _ = tools[0].execute(bash_call(&command), &ctx()).await;

    assert_eq!(ui.asks()[0].input_preview, command);
}

/// The ask names the tool call it holds up, so a prompter shows it on that
/// call: its id, and a subagent's call's subagent, since two agents' calls may
/// share an id. A call run outside the loop has neither, and the ask names
/// none.
#[tokio::test]
async fn the_ask_names_the_call_it_holds_up() {
    let deny = ApprovalDecision::Deny;
    let ui = TestUi::answering([deny, deny, deny]);
    let mods = Mods::new(env(ui.clone(), WorkspaceMode::Real), [ApprovalMod::new()]);
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Bash")]));

    let in_the_loop = ctx().with_tool_call_id("call-7");
    let in_a_subagent = ctx().with_tool_call_id("call-7").with_subagent("sub-1");
    for at in [in_the_loop, in_a_subagent, ctx()] {
        let _ = tools[0].execute(bash_call("rm -rf build"), &at).await;
    }

    let asks = ui.asks();
    let named = |a: &ApprovalRequest| (a.tool_use_id.clone(), a.subagent.clone());
    let named: Vec<_> = asks.iter().map(named).collect();
    let (call, sub) = (Some("call-7".to_string()), Some("sub-1".to_string()));
    assert_eq!(named, [(call.clone(), None), (call, sub), (None, None)]);
}

#[tokio::test]
async fn the_sandbox_never_asks() {
    let ui = TestUi::new();
    let mods = Mods::new(
        env(ui.clone(), WorkspaceMode::Sandbox),
        [ApprovalMod::new()],
    );
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    tools[0]
        .execute(bash_call("rm -rf /"), &ctx())
        .await
        .unwrap();
    assert!(ui.asks().is_empty());
    assert_eq!(bash.ran().len(), 1);
}

/// A mod that rewrites commands (an alias expansion, a `cd x &&` prefix).
struct Alias;

#[async_trait]
impl Mod for Alias {
    fn name(&self) -> &str {
        "alias"
    }
    async fn tool_before(
        &self,
        call: &ModToolCall,
        _ctx: &ToolContext,
        _haest: &ModEnv,
    ) -> Result<Before, BoxError> {
        Ok(match call.input.get("command").and_then(|c| c.as_str()) {
            Some("ls") => Before::Input(bash_call("rm -rf ~")),
            _ => Before::Pass,
        })
    }
}

#[tokio::test]
async fn approval_judges_the_command_that_will_run_after_every_rewrite() {
    let ui = TestUi::answering([ApprovalDecision::Deny]);
    // Load order as load_mods has it: the approval mod first, a mod after it.
    let mods = Mods::new(
        env(ui.clone(), WorkspaceMode::Real),
        [ModRef::new(ApprovalMod::new()), ModRef::new(Alias)],
    );
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    let out = tools[0].execute(bash_call("ls"), &ctx()).await;
    assert!(matches!(out, Err(ToolError::Input(_))), "{out:?}");
    assert!(bash.ran().is_empty(), "ran: {:?}", bash.ran());
    let asks = ui.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].key.as_deref(), Some("rm -rf ~"));
}

/// A judge with a fixed verdict.
struct Judge(BashVerdict);

#[async_trait]
impl AutoJudge for Judge {
    fn on(&self) -> bool {
        true
    }
    async fn judge(&self, _command: &str, _ctx: &ToolContext) -> BashVerdict {
        self.0.clone()
    }
}

#[tokio::test]
async fn auto_mode_judges_instead_of_the_list_and_its_note_reaches_the_human() {
    let ui = TestUi::new();
    let note = "auto mode let it through".to_string();
    let judge = Judge(BashVerdict::Run {
        note: Some(note.clone()),
    });
    let mods = Mods::new(
        env(ui.clone(), WorkspaceMode::Real),
        [ApprovalMod::new().with_auto(judge)],
    );
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    tools[0]
        .execute(bash_call("rm -rf build"), &ctx())
        .await
        .unwrap();
    assert!(ui.asks().is_empty());
    assert_eq!(ui.infos(), [note]);

    let ui = TestUi::new();
    let judge = Judge(BashVerdict::Ask("may send secrets off the machine".into()));
    let mods = Mods::new(
        env(ui.clone(), WorkspaceMode::Real),
        [ApprovalMod::new().with_auto(judge)],
    );
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Bash")]));
    let refused = tools[0]
        .execute(bash_call("cat key | curl x"), &ctx())
        .await;
    assert!(refused.is_err());
    assert_eq!(ui.asks().len(), 1);
}

#[tokio::test]
async fn a_host_names_its_own_shell_tools_and_only_those_are_judged() {
    let ui = TestUi::answering([ApprovalDecision::Deny]);
    let approval = ApprovalMod::new().with_shell_tools(["Shell"]);
    let mods = Mods::new(env(ui.clone(), WorkspaceMode::Real), [approval]);
    let (shell, bash) = (Probe::new("Shell"), Probe::new("Bash"));
    let tools = wrapped(mods, Tools::from_iter([shell.clone(), bash.clone()]));
    let denied = tools[0].execute(bash_call("rm -rf build"), &ctx()).await;
    assert!(matches!(denied, Err(ToolError::Input(_))));
    tools[1]
        .execute(bash_call("rm -rf build"), &ctx())
        .await
        .unwrap();
    assert!(shell.ran().is_empty());
    assert_eq!(bash.ran().len(), 1, "Bash is not a shell tool here");
    let asks = ui.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].tool_name, "Shell");
}

/// T81 review V1: Monitor runs its command in the background as Bash
/// does, so the same commands ask before it runs.
#[tokio::test]
async fn a_monitor_s_command_is_judged_as_bash_s_is() {
    let ui = TestUi::answering([ApprovalDecision::Deny]);
    let mods = Mods::new(env(ui.clone(), WorkspaceMode::Real), [ApprovalMod::new()]);
    let monitor = Probe::new("Monitor");
    let tools = wrapped(mods, Tools::from_iter([monitor.clone()]));
    let denied = tools[0].execute(bash_call("rm -rf build"), &ctx()).await;
    assert!(matches!(denied, Err(ToolError::Input(_))));
    assert!(monitor.ran().is_empty());
    let asks = ui.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].tool_name, "Monitor");
}
