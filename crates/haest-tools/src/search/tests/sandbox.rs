//! Grep through the sandbox's rg (bashkit): the argv the tool builds is one it
//! takes, and a target that looks like a flag is still a path there.

use std::path::Path;

use haest_core::{
    fs::MemFs,
    tool::{Tool, ToolContext},
};
use haest_workspace::SandboxWorkspace;
use serde_json::json;

use super::super::GrepTool;
use crate::testkit::{CWD, input};

fn sandbox<P: AsRef<Path>>(files: impl IntoIterator<Item = (P, &'static str)>) -> ToolContext {
    ToolContext::new(CWD, SandboxWorkspace::over(MemFs::from_files(files)))
}

#[tokio::test]
async fn the_sandbox_rg_takes_the_argv_and_searches_a_flag_like_target_as_a_path() {
    let c = sandbox([
        ("/p/src/a.ts", "const needle = 1\n"),
        ("/p/--pre=sh", "needle\n"),
    ]);
    let content = GrepTool
        .execute(
            input(json!({"pattern": "needle", "path": "src", "output_mode": "content"})),
            &c,
        )
        .await
        .unwrap();
    assert!(content.content.contains("a.ts:1:const needle"));
    let flag_like = GrepTool
        .execute(input(json!({"pattern": "needle", "path": "--pre=sh"})), &c)
        .await
        .unwrap();
    let printed = flag_like.content.trim();
    assert_eq!(printed.strip_prefix("./").unwrap_or(printed), "--pre=sh");
}

/// The sandbox's rg prints its lines as real rg does: the data read back
/// from them names each match's file and line, context asked for or not.
#[tokio::test]
async fn the_sandbox_rgs_lines_read_back_as_matches() {
    let c = sandbox([
        ("/p/d/2024-11-30.md", "a\nneedle 1\nb\nc\nd\ne\nneedle 2\n"),
        ("/p/d/b.txt", "needle x:3:y\n"),
    ]);
    for context in [0, 1] {
        let call =
            json!({"pattern": "needle", "path": "d", "output_mode": "content", "context": context});
        let out = GrepTool.execute(input(call), &c).await.unwrap();
        let mut got: Vec<(String, u64)> = out.structured.unwrap()["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let name = m["path"].as_str().unwrap().rsplit('/').next().unwrap();
                (name.to_string(), m["line"].as_u64().unwrap())
            })
            .collect();
        got.sort();
        let want = [("2024-11-30.md", 2), ("2024-11-30.md", 7), ("b.txt", 1)];
        let want: Vec<(String, u64)> = want.iter().map(|(n, l)| (n.to_string(), *l)).collect();
        assert_eq!(got, want, "context {context}: {}", out.content);
    }
}
