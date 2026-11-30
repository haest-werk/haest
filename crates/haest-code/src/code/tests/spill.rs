//! A printout cut to fit the result is written whole to the spill directory,
//! and the line after the fence names the file.

use std::{path::Path, sync::Arc};

use haest_core::{Tools, fs::Fs, tool::MAX_TOOL_OUTPUT};
use serde_json::json;

use super::{code_over, own_lines, run_in};
use crate::testkit::{MemWorkspace, ctx};

const SPILL: &str = "/p/.spill";

/// The files in the spill directory, with their contents.
async fn spilled(ws: &Arc<MemWorkspace>) -> Vec<(String, String)> {
    let Ok(entries) = ws.mem.read_dir(Path::new(SPILL)).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries {
        let path = format!("{SPILL}/{}", e.name);
        let text = ws.contents(&path).await.unwrap_or_default();
        out.push((path, text));
    }
    out
}

/// The line right after the fence, if any.
fn after_fence(content: &str) -> Option<&str> {
    own_lines(content).first().copied()
}

#[tokio::test]
async fn a_cut_printout_is_written_whole_and_the_line_after_the_fence_names_it() {
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws.clone()).with_spill_dir(SPILL);
    let code = "console.log('first line'); return 'x'.repeat(100000) + 'LAST'";
    let out = run_in(&code_over(Tools::new(), &[]), code, json!({}), &c).await;
    assert!(
        out.content.chars().count() <= MAX_TOOL_OUTPUT,
        "fits one result"
    );
    let files = spilled(&ws).await;
    assert_eq!(files.len(), 1, "{files:?}");
    let (path, whole) = &files[0];
    assert!(whole.contains("first line") && whole.contains("LAST"));
    assert!(whole.chars().count() > 100_000);
    let line = after_fence(&out.content).expect("a line after the fence");
    assert!(line.contains(path.as_str()), "{line}");
}

#[tokio::test]
async fn a_printout_that_fits_or_has_nowhere_to_go_writes_nothing() {
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws.clone()).with_spill_dir(SPILL);
    let small = run_in(&code_over(Tools::new(), &[]), "return 1", json!({}), &c).await;
    assert_eq!(after_fence(&small.content), None);
    assert!(spilled(&ws).await.is_empty());
    let bare = ctx(ws.clone());
    let big = "return 'x'.repeat(100000)";
    let cut = run_in(&code_over(Tools::new(), &[]), big, json!({}), &bare).await;
    assert_eq!(after_fence(&cut.content), None, "no spill dir: as before");
}

/// A run that prints nothing has nothing that was cut: the note that stands
/// in for its printout is not a printout to save.
#[tokio::test]
async fn a_run_that_prints_nothing_writes_no_file() {
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws.clone()).with_spill_dir(SPILL);
    let out = run_in(&code_over(Tools::new(), &[]), "const x = 1", json!({}), &c).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(after_fence(&out.content), None, "{}", out.content);
    assert_eq!(spilled(&ws).await, []);
}

/// Console output past the run's cap is dropped before there is a printout
/// to save: the file holds what was kept, and its line says something else
/// than the line of a file that is the whole printout.
#[tokio::test]
async fn a_file_missing_the_console_output_the_cap_dropped_is_not_called_whole() {
    // The line after the fence, less what names this file: its path and size.
    let said = |code: &'static str| async move {
        let ws = MemWorkspace::from_files::<&str, &str>([]);
        let c = ctx(ws.clone()).with_spill_dir(SPILL);
        let out = run_in(&code_over(Tools::new(), &[]), code, json!({}), &c).await;
        let files = spilled(&ws).await;
        assert_eq!(files.len(), 1, "{files:?}");
        let (path, kept) = files.into_iter().next().expect("one file");
        let line = after_fence(&out.content).expect("a line after the fence");
        assert!(line.contains(path.as_str()), "{line}");
        let line: String = line.replace(path.as_str(), "FILE");
        let line: String = line.chars().filter(|c| !c.is_ascii_digit()).collect();
        (line, kept)
    };
    let (cut_short, kept) =
        said("for (let i = 0; i < 3000; i++) console.log('y'.repeat(100)); console.log('LAST')")
            .await;
    assert!(!kept.contains("LAST"), "the cap dropped the end");
    let (whole, kept) = said("console.log('first'); return 'x'.repeat(100000) + 'LAST'").await;
    assert!(kept.contains("first") && kept.contains("LAST"));
    assert_ne!(cut_short, whole);
    let (another, _) = said("console.log('one'); return 'z'.repeat(90000)").await;
    assert_eq!(whole, another, "two whole files read the same");
}
