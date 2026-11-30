//! Grep against the REAL rg, when it is installed: the only way to know rg
//! takes our argv and prints what we read.

use std::path::{Path, PathBuf};

use haest_core::tool::ToolError;
use serde_json::json;

use super::{fixture, grep_real, has_rg};

#[tokio::test]
async fn grep_finds_files_content_honours_glob_and_takes_a_pattern_that_starts_with_a_dash() {
    if !has_rg() {
        eprintln!("rg is not installed: skipping the real-rg grep test");
        return;
    }
    let fx = fixture();
    let dir = fx.path();
    let files = grep_real(dir, json!({"pattern": "needle"})).await.unwrap();
    assert!(files.content.contains("src/a.ts"));
    let content = grep_real(
        dir,
        json!({"pattern": "needle", "output_mode": "content", "glob": "*.ts"}),
    )
    .await
    .unwrap();
    assert!(content.content.contains(":1:const needle"));
    let none = grep_real(dir, json!({"pattern": "zzz"})).await.unwrap();
    assert!(!none.is_error);
    assert!(!none.content.contains("src/"));
    let dash = grep_real(dir, json!({"pattern": "-rf"})).await.unwrap();
    assert!(dash.content.contains("flags.txt"));
}

#[tokio::test]
async fn a_path_that_looks_like_a_flag_is_searched_as_a_path_and_runs_nothing() {
    if !has_rg() {
        eprintln!("rg is not installed: skipping the real-rg grep test");
        return;
    }
    let fx = fixture();
    let dir = fx.path();
    let ran = dir.join("ran");
    // Read as a flag, `--pre=sh` runs every file under cwd through sh: this one leaves a mark.
    std::fs::write(dir.join("mark.sh"), format!("touch '{}'\n", ran.display())).unwrap();
    let missing = grep_real(dir, json!({"pattern": "x", "path": "--pre=sh"})).await;
    assert!(!ran.exists(), "rg ran the files under cwd as scripts");
    assert!(matches!(missing, Err(ToolError::Input(_))));
    std::fs::write(dir.join("--pre=sh"), "x\n").unwrap();
    let found = grep_real(dir, json!({"pattern": "x", "path": "--pre=sh"}))
        .await
        .unwrap();
    assert_eq!(
        same_file(dir, found.content.trim()),
        same_file(dir, "--pre=sh")
    );
    assert!(!ran.exists());
}

/// Where a path rg printed (relative to `dir`) really is.
fn same_file(dir: &Path, printed: &str) -> PathBuf {
    std::fs::canonicalize(dir.join(printed)).expect("rg printed a real path")
}

#[tokio::test]
async fn the_real_rg_reports_what_it_found_beside_an_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;
    if !has_rg() {
        eprintln!("rg is not installed: skipping the real-rg grep test");
        return;
    }
    let fx = fixture();
    let locked = fx.path().join("src/locked.ts");
    std::fs::write(&locked, "needle\n").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        eprintln!("running as a user who reads mode-000 files: skipping");
        return;
    }
    let r = grep_real(fx.path(), json!({"pattern": "needle", "path": "src"})).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
    let r = r.unwrap();
    assert!(r.content.contains("src/a.ts"));
    assert!(r.content.contains("locked.ts"));
    // What the text says in its note, the data says too: a program that
    // reads only the data must not take this for every match.
    let data = r.structured.unwrap();
    let files = data["files"].as_array().unwrap();
    assert!(
        files
            .iter()
            .all(|f| !f.as_str().unwrap().contains("locked"))
    );
    assert_eq!(files.len(), 1);
    assert_eq!(data["truncated"], json!(true));
    let all = grep_real(fx.path(), json!({"pattern": "needle", "path": "src"})).await;
    assert_eq!(all.unwrap().structured.unwrap()["truncated"], json!(false));
}
