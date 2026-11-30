//! Glob: walks the workspace Fs, newest first, capped.

use std::time::Duration;

use haest_core::tool::Tool;
use serde_json::json;

use super::super::GlobTool;
use crate::{
    files::WriteTool,
    program::PROGRAM_GLOB_PATHS,
    testkit::{TestWorkspace, ctx, input},
};

#[tokio::test]
async fn glob_skips_node_modules_and_finds_files_write_created() {
    let ws = TestWorkspace::from_files([
        ("/p/src/a.ts", "const needle = 1\n"),
        ("/p/src/b.md", "no match here\n"),
        ("/p/node_modules/x/c.ts", "needle\n"),
    ]);
    let c = ctx(ws);
    WriteTool
        .execute(
            input(json!({"file_path": "src/new.ts", "content": "x"})),
            &c,
        )
        .await
        .unwrap();
    let r = GlobTool
        .execute(input(json!({"pattern": "**/*.ts"})), &c)
        .await
        .unwrap();
    assert!(r.content.contains("src/a.ts"));
    assert!(r.content.contains("src/new.ts"));
    assert!(!r.content.contains("node_modules"));
}

#[tokio::test]
async fn glob_lists_the_newest_first_and_caps_the_list() {
    let ws = TestWorkspace::from_files([("/p/old.txt", "")]);
    let c = ctx(ws);
    tokio::time::sleep(Duration::from_millis(5)).await;
    WriteTool
        .execute(input(json!({"file_path": "new.txt", "content": ""})), &c)
        .await
        .unwrap();
    let r = GlobTool
        .execute(input(json!({"pattern": "*.txt"})), &c)
        .await
        .unwrap();
    assert_eq!(
        r.content.lines().collect::<Vec<_>>(),
        ["/p/new.txt", "/p/old.txt"]
    );
    let many = TestWorkspace::from_files((0..250).map(|i| (format!("/q/f{i}.ts"), "")));
    let r = GlobTool
        .execute(input(json!({"pattern": "*.ts", "path": "/q"})), &ctx(many))
        .await
        .unwrap();
    assert_eq!(
        r.content.lines().filter(|l| l.starts_with("/q/")).count(),
        200
    );
    let note = r.content.lines().last().unwrap();
    assert!(!note.starts_with("/q/") && note.contains("50"));
    // As data: the same 200 paths, and that more matched.
    let data = r.structured.unwrap();
    assert_eq!(data["files"].as_array().unwrap().len(), 200);
    assert_eq!(data["truncated"], json!(true));
}

/// The 200 cap keeps the model's context small; a program's call has none
/// to keep.
#[tokio::test]
async fn a_programs_glob_lists_past_the_models_cap() {
    let many = TestWorkspace::from_files((0..250).map(|i| (format!("/q/f{i}.ts"), "")));
    let c = ctx(many).with_program(true);
    let r = GlobTool
        .execute(input(json!({"pattern": "*.ts", "path": "/q"})), &c)
        .await
        .unwrap();
    let data = r.structured.unwrap();
    assert_eq!(data["files"].as_array().unwrap().len(), 250);
    assert_eq!(data["truncated"], json!(false));
}

#[tokio::test]
async fn a_programs_glob_stops_at_its_own_cap_and_says_so() {
    let files = (0..PROGRAM_GLOB_PATHS + 3).map(|i| (format!("/q/f{i}.ts"), ""));
    let c = ctx(TestWorkspace::from_files(files)).with_program(true);
    let r = GlobTool
        .execute(input(json!({"pattern": "*.ts", "path": "/q"})), &c)
        .await
        .unwrap();
    let data = r.structured.unwrap();
    assert_eq!(data["files"].as_array().unwrap().len(), PROGRAM_GLOB_PATHS);
    assert_eq!(data["truncated"], json!(true));
}

#[tokio::test]
async fn glob_data_lists_the_paths_the_text_does() {
    let ws = TestWorkspace::from_files([("/p/a.ts", ""), ("/p/b.md", "")]);
    let r = GlobTool
        .execute(input(json!({"pattern": "*.ts"})), &ctx(ws))
        .await
        .unwrap();
    assert_eq!(
        r.structured,
        Some(json!({"files": ["/p/a.ts"], "truncated": false}))
    );
}

/// A folder the walk may not read is files the answer does not have: the
/// text says so and the data is truncated, where both read as "that is
/// all". On the real disk, with a folder nobody may list.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_the_walk_cannot_read_is_named_and_the_data_says_some_is_missing() {
    use std::{fs, os::unix::fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(dir.path().join("a.ts"), "").unwrap();
    fs::write(locked.join("b.ts"), "").unwrap();
    let glob = || async {
        let ws = haest_workspace::RealWorkspace::new(std::env::vars().collect());
        let c = haest_core::tool::ToolContext::new(dir.path(), ws);
        GlobTool
            .execute(input(json!({"pattern": "**/*.ts"})), &c)
            .await
            .unwrap()
    };
    let open = glob().await;
    assert_eq!(open.structured.as_ref().unwrap()["truncated"], json!(false));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&locked).is_ok() {
        eprintln!("this user (root) reads every folder: skipping");
        return;
    }
    let shut = glob().await;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    let data = shut.structured.unwrap();
    assert_eq!(data["files"].as_array().unwrap().len(), 1, "{data}");
    assert_eq!(data["truncated"], json!(true));
    let said: Vec<&str> = shut
        .content
        .lines()
        .filter(|l| !open.content.lines().any(|o| o == *l))
        .collect();
    assert_eq!(said.len(), 1, "{}", shut.content);
    assert!(said[0].contains("locked"), "{}", said[0]);
}
