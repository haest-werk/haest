//! Bash. The workspace is scripted: killing a
//! command at its timeout and sharing one file system with the tools are the
//! WORKSPACE's job, and haest-workspace's tests defend them. These defend what
//! Bash asks of the workspace and what it makes of the answer.

use std::{path::PathBuf, sync::Arc, time::Duration};

use haest_core::{
    tool::{Tool, ToolError, ToolOutput},
    workspace::ExecResult,
};
use serde_json::{Value, json};

use super::{BashOptions, BashTool};
use crate::testkit::{Call, TestWorkspace, ctx, input};

fn answering(answer: impl Fn(&Call) -> ExecResult + Send + Sync + 'static) -> Arc<TestWorkspace> {
    TestWorkspace::answering([("/p/.keep", "")], answer)
}

async fn bash(ws: &Arc<TestWorkspace>, v: Value) -> Result<ToolOutput, ToolError> {
    BashTool::default()
        .execute(input(v), &ctx(ws.clone()))
        .await
}

#[tokio::test]
async fn reports_exit_code_and_output_as_a_shell_result() {
    let ws = answering(|_| ExecResult {
        stdout: "out\n".into(),
        stderr: "err\n".into(),
        exit_code: 3,
        timed_out: false,
    });
    let r = bash(&ws, json!({"command": "echo out; echo err >&2; exit 3"}))
        .await
        .unwrap();
    assert!(r.is_error);
    assert!(r.content.contains("out") && r.content.contains("err"));
    let res = r.result.unwrap();
    assert_eq!(res["kind"], "shell");
    assert_eq!(res["exitCode"], 3);
    assert_eq!(res["stdout"], "out\n");
    assert_eq!(res["stderr"], "err\n");
    let calls = ws.calls();
    assert!(calls[0].shell);
    assert_eq!(calls[0].argv, ["echo out; echo err >&2; exit 3"]);
    assert_eq!(calls[0].cwd, PathBuf::from("/p"));
}

/// What the command did is data too, a failed command included: a program
/// reads its exit code instead of catching an error.
#[tokio::test]
async fn a_finished_command_is_data_a_non_zero_exit_and_a_timeout_included() {
    let ws = answering(|c| ExecResult {
        stdout: "out\n".into(),
        stderr: "err\n".into(),
        exit_code: if c.argv[0].contains("slow") { 137 } else { 3 },
        timed_out: c.argv[0].contains("slow"),
    });
    let failed = bash(&ws, json!({"command": "exit 3"})).await.unwrap();
    assert_eq!(
        failed.structured,
        Some(
            json!({"stdout": "out\n", "stderr": "err\n", "exitCode": 3, "timedOut": false, "truncated": false})
        )
    );
    let slow = bash(&ws, json!({"command": "slow"})).await.unwrap();
    assert_eq!(slow.structured.unwrap()["timedOut"], json!(true));
    let schema = BashTool::default().output_schema().unwrap();
    assert_eq!(schema["required"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn a_clean_exit_is_not_an_error() {
    let ws = answering(|_| ExecResult::default());
    let r = bash(&ws, json!({"command": "true"})).await.unwrap();
    assert!(!r.is_error);
    assert!(
        !r.content.is_empty(),
        "the model is told there was no output"
    );
}

#[tokio::test]
async fn a_timeout_ends_the_command_and_reports_it_as_an_error() {
    let ws = answering(|c| ExecResult {
        timed_out: c.timeout <= Duration::from_secs(1),
        exit_code: 0,
        ..Default::default()
    });
    let r = bash(
        &ws,
        json!({"command": "while true; do sleep 1; done", "timeout": 1000}),
    )
    .await
    .unwrap();
    assert_eq!(ws.calls()[0].timeout, Duration::from_millis(1000));
    assert!(r.is_error);
}

#[tokio::test]
async fn the_timeout_is_clamped_and_the_default_is_the_hosts() {
    let ws = answering(|_| ExecResult::default());
    bash(&ws, json!({"command": "a", "timeout": 5}))
        .await
        .unwrap();
    bash(&ws, json!({"command": "b", "timeout": "99999999"}))
        .await
        .unwrap();
    bash(&ws, json!({"command": "c"})).await.unwrap();
    let tool = BashTool::new(BashOptions::default().with_default_timeout(Duration::from_secs(30)));
    tool.execute(input(json!({"command": "d"})), &ctx(ws.clone()))
        .await
        .unwrap();
    // A host's max holds the model's ask, and the description says it.
    let patient = BashTool::new(
        BashOptions::default()
            .with_default_timeout(Duration::from_secs(300))
            .with_max_timeout(Duration::from_secs(1_800)),
    );
    for asked in [
        json!({"command": "e", "timeout": 99_999_999}),
        json!({"command": "f"}),
    ] {
        patient
            .execute(input(asked), &ctx(ws.clone()))
            .await
            .unwrap();
    }
    assert!(
        patient
            .description()
            .contains("Default timeout 300s, max 1800s"),
        "{}",
        patient.description()
    );
    // A default past the max is cut to it.
    BashTool::new(
        BashOptions::default()
            .with_default_timeout(Duration::from_secs(900))
            .with_max_timeout(Duration::from_secs(60)),
    )
    .execute(input(json!({"command": "g"})), &ctx(ws.clone()))
    .await
    .unwrap();
    let timeouts: Vec<_> = ws.calls().iter().map(|c| c.timeout.as_secs()).collect();
    assert_eq!(timeouts, [1, 600, 120, 30, 1_800, 300, 60]);
    assert!(matches!(
        bash(&ws, json!({"command": "e", "timeout": "soon"})).await,
        Err(ToolError::Input(_))
    ));
    assert!(matches!(
        bash(&ws, json!({})).await,
        Err(ToolError::Input(_))
    ));
}

#[tokio::test]
async fn long_output_keeps_both_ends_and_says_it_was_cut() {
    let ws = answering(|_| ExecResult::ok(format!("HEAD{}TAIL", "x".repeat(100_000))));
    let r = bash(&ws, json!({"command": "big"})).await.unwrap();
    assert!(r.content.starts_with("HEAD") && r.content.ends_with("TAIL"));
    assert!(r.content.len() < 40_000);
    assert_eq!(r.result.unwrap()["truncated"], true);
}

/// A `tool.after` hook may read only the text, so the data holds nothing
/// the text does not show: both are cut the same way.
#[tokio::test]
async fn the_data_holds_nothing_the_text_does_not_show() {
    const TOKEN: &str = "tok-4f9a2c";
    // Whole, stdout fits its own cut; with stderr after it, the two do not.
    let stdout = format!("{}{TOKEN}{}", "o".repeat(20_000), "o".repeat(9_000));
    let ws = answering(move |_| ExecResult {
        stdout: stdout.clone(),
        stderr: "e".repeat(20_000),
        ..Default::default()
    });
    let r = bash(&ws, json!({"command": "noisy"})).await.unwrap();
    let data = r.structured.unwrap();
    for stream in ["stdout", "stderr"] {
        let held = data[stream].as_str().unwrap();
        assert!(
            r.content.contains(held),
            "{stream} holds more than the text"
        );
    }
    assert_eq!(data["truncated"], true);
    assert_eq!(r.result.unwrap()["truncated"], true);
    // Both ends of each stream are kept.
    assert!(r.content.starts_with("ooo") && r.content.ends_with("eee"));
}

#[test]
fn without_a_job_hub_there_is_no_background_switch() {
    let p = BashTool::default().parameters();
    assert!(p["properties"].get("run_in_background").is_none());
    let c = BashTool::default().canonical_input(&input(json!({"command": "ls", "timeout": 5})));
    assert_eq!(json!(c), json!({"command": "ls", "timeoutMs": 5}));
}

#[tokio::test]
async fn without_a_job_hub_run_in_background_runs_the_command_now() {
    let ws = answering(|_| ExecResult::ok("now\n"));
    let r = bash(&ws, json!({"command": "x", "run_in_background": true}))
        .await
        .unwrap();
    assert_eq!(ws.calls().len(), 1);
    assert_eq!(r.result.unwrap()["stdout"], "now\n");
}

/// A program's call resolves to the data, not to the text the model reads:
/// Bash describes itself to a program in its own words, and the model's
/// description stays the model's.
#[test]
fn a_program_reads_its_own_description_of_bash() {
    let bash = BashTool::new(BashOptions::default());
    assert_ne!(bash.program_description(), bash.description());
}

/// T164: guidance adds to what Bash says even with no background jobs (it
/// asks for `description` on every call), and never changes its schema: the
/// param stays optional, as Claude Code has it.
#[test]
fn guidance_adds_to_bash_text_without_jobs_and_never_changes_its_schema() {
    let bash = |on: bool| BashTool::new(BashOptions::default().with_guidance(on));
    let (off, on) = (bash(false), bash(true));
    assert_ne!(off.description(), on.description());
    assert_eq!(off.parameters(), on.parameters());
    assert!(on.parameters()["properties"]["description"].is_object());
    assert_eq!(on.parameters()["required"], serde_json::json!(["command"]));
}

/// T81: with background jobs, guidance is what teaches waiting; off, Bash
/// keeps 0.8.0's plain background text.
#[test]
fn with_jobs_guidance_picks_the_waiting_text() {
    let bash = |on: bool| {
        let jobs = crate::jobs::JobHub::new(crate::inbox::NoInbox);
        BashTool::new(BashOptions::default().with_jobs(jobs).with_guidance(on)).description()
    };
    let (off, on) = (bash(false), bash(true));
    assert!(on.contains(super::wait::BACKGROUND));
    assert!(off.contains(super::wait::BACKGROUND_PLAIN));
    assert!(!off.contains(super::wait::BACKGROUND));
}
