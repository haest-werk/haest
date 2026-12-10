//! Grep (Glob is in `glob.rs`). Grep runs against
//! the REAL rg when it is installed (`real.rs`) and the sandbox's rg
//! (`sandbox.rs`): the argv must be one both accept. The exit codes are pinned
//! here with a scripted workspace, and what an answer leaves out in `cut.rs`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use async_trait::async_trait;
use haest_core::{
    fs::{FsRef, MemFs},
    tool::{Tool, ToolContext, ToolError, ToolOutput},
    workspace::{ExecOptions, ExecResult, Workspace, WorkspaceMode},
};
use serde_json::{Value, json};

use super::GrepTool;
use crate::testkit::{TestWorkspace, ctx, input};

mod cut;
mod data;
mod glob;
mod program;
mod real;
mod sandbox;

/// Programs run for real in a directory on disk: the only way to know rg takes our argv.
struct HostRun;

#[async_trait]
impl Workspace for HostRun {
    fn mode(&self) -> WorkspaceMode {
        WorkspaceMode::Real
    }
    fn fs(&self) -> FsRef {
        MemFs::new().into()
    }
    async fn shell(&self, _: &str, _: ExecOptions) -> ExecResult {
        unreachable!("Grep never runs a shell")
    }
    async fn run(&self, argv: &[String], opts: ExecOptions) -> ExecResult {
        let out = tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(&opts.cwd)
            .output()
            .await
            .expect("spawn");
        ExecResult {
            stdout: String::from_utf8_lossy(&out.stdout).into(),
            stderr: String::from_utf8_lossy(&out.stderr).into(),
            exit_code: out.status.code().unwrap_or(-1),
            timed_out: false,
        }
    }
    fn prompt_note(&self) -> String {
        String::new()
    }
}

/// A project on disk: src/a.ts has the needle, src/b.md does not, node_modules has one too.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    put("src/a.ts", "const needle = 1\n");
    put("src/b.md", "no match here\n");
    put("node_modules/x/c.ts", "needle\n");
    put("src/flags.txt", "use -rf here\n");
    dir
}

fn has_rg() -> bool {
    std::process::Command::new("rg")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

async fn grep_real(dir: &Path, v: Value) -> Result<ToolOutput, ToolError> {
    GrepTool
        .execute(input(v), &ToolContext::new(dir, Arc::new(HostRun)))
        .await
}

fn rg_answering(answer: ExecResult) -> Arc<TestWorkspace> {
    TestWorkspace::answering([("/p/.keep", "")], move |_| answer.clone())
}

#[tokio::test]
async fn grep_builds_one_argv_with_the_pattern_behind_e() {
    let ws = rg_answering(ExecResult::ok("a.ts\n"));
    let call = json!({"pattern": "x", "path": "src", "output_mode": "content", "-i": true,
        "glob": "*.ts", "context": 2.7, "multiline": "true"});
    GrepTool
        .execute(input(call), &ctx(ws.clone()))
        .await
        .unwrap();
    let calls = ws.calls();
    assert_eq!(calls.len(), 1);
    assert!(!calls[0].shell);
    assert_eq!(calls[0].cwd, PathBuf::from("/p"));
    assert_eq!(
        calls[0].argv,
        [
            "rg",
            "-n",
            "-i",
            "-U",
            "--multiline-dotall",
            "--glob",
            "*.ts",
            "-B",
            "2",
            "-A",
            "2",
            "-e",
            "x",
            "src"
        ]
    );
    GrepTool
        .execute(
            input(json!({"pattern": "y", "context": 3})),
            &ctx(ws.clone()),
        )
        .await
        .unwrap();
    assert_eq!(ws.calls()[1].argv, ["rg", "-l", "-e", "y", "."]);
    // A target rg would read as a flag, or a bare `-` it would read as stdin, names a file.
    for (path, arg) in [("--pre=rm", "./--pre=rm"), ("-", "./-")] {
        GrepTool
            .execute(
                input(json!({"pattern": "y", "path": path})),
                &ctx(ws.clone()),
            )
            .await
            .unwrap();
        assert_eq!(
            ws.calls().last().unwrap().argv,
            ["rg", "-l", "-e", "y", arg]
        );
    }
    let bad = GrepTool
        .execute(
            input(json!({"pattern": "y", "output_mode": "lines"})),
            &ctx(ws),
        )
        .await;
    assert!(matches!(bad, Err(ToolError::Input(_))));
}

async fn grep_with(answer: ExecResult) -> Result<ToolOutput, ToolError> {
    GrepTool
        .execute(input(json!({"pattern": "x"})), &ctx(rg_answering(answer)))
        .await
}

#[tokio::test]
async fn exit_one_alone_is_no_match_but_a_complaint_or_a_missing_rg_is_an_error() {
    let fail = |code: i32, stderr: &str| ExecResult {
        exit_code: code,
        stderr: stderr.into(),
        ..Default::default()
    };
    let none = grep_with(fail(1, " \n")).await.unwrap();
    assert!(!none.is_error);
    assert!(matches!(
        grep_with(fail(1, "unknown flag")).await,
        Err(ToolError::Input(_))
    ));
    assert!(matches!(
        grep_with(fail(2, "")).await,
        Err(ToolError::Input(_))
    ));
    assert!(matches!(
        grep_with(fail(127, "")).await,
        Err(ToolError::Input(_))
    ));
}
