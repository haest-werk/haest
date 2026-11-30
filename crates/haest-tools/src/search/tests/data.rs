//! Grep's data from the REAL rg: its lines read back as matches and counts.

use serde_json::json;

use super::{fixture, grep_real, has_rg};

/// A match's file, line and text, for a directory and for one file (whose
/// lines carry no path), with context, and a file named for a date.
#[tokio::test]
async fn real_rgs_lines_read_back_as_matches_and_counts() {
    if !has_rg() {
        eprintln!("rg is not installed: skipping the real-rg grep test");
        return;
    }
    let fx = fixture();
    let dir = fx.path();
    std::fs::write(dir.join("src/2024-11-30.md"), "x\nneedle: 1\ny\n").unwrap();
    let call = json!({"pattern": "needle", "path": "src", "output_mode": "content", "context": 1});
    let out = grep_real(dir, call).await.unwrap().structured.unwrap();
    let mut got: Vec<(String, u64, String)> = out["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let path = m["path"].as_str().unwrap().to_string();
            let text = m["text"].as_str().unwrap().to_string();
            (path, m["line"].as_u64().unwrap(), text)
        })
        .collect();
    got.sort();
    // Absolute, as Glob's paths are.
    let at = |p: &str| dir.join(p).display().to_string();
    assert_eq!(
        got,
        [
            (at("src/2024-11-30.md"), 2, "needle: 1".to_string()),
            (at("src/a.ts"), 1, "const needle = 1".to_string())
        ]
    );
    let one = json!({"pattern": "needle", "path": "src/a.ts", "output_mode": "count"});
    let count = grep_real(dir, one).await.unwrap().structured.unwrap();
    assert_eq!(
        count["counts"],
        json!([{"path": at("src/a.ts"), "count": 1}])
    );
    let none = grep_real(dir, json!({"pattern": "zzz"})).await.unwrap();
    assert_eq!(none.structured.unwrap()["files"], json!([]));
}
