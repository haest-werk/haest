//! A printout cut to fit the result is written whole to the spill directory,
//! and the line after the fence names the file.

use std::{path::Path, sync::Arc};

use haest_core::{Tools, fs::Fs, tool::MAX_TOOL_OUTPUT};
use serde_json::json;

use super::{code_over, run_in};
use crate::{
    code::OUTPUT_END,
    testkit::{MemWorkspace, ctx},
};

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
    let mut lines = content.split('\n');
    lines.find(|l| *l == OUTPUT_END)?;
    lines.next()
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
/// to save: the file holds what was kept, and its line does not call that
/// the whole.
#[tokio::test]
async fn a_file_missing_the_console_output_the_cap_dropped_is_not_called_whole() {
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws.clone()).with_spill_dir(SPILL);
    let code = "for (let i = 0; i < 3000; i++) console.log('y'.repeat(100)); console.log('LAST')";
    let out = run_in(&code_over(Tools::new(), &[]), code, json!({}), &c).await;
    let files = spilled(&ws).await;
    assert_eq!(files.len(), 1, "{files:?}");
    let (path, kept) = &files[0];
    assert!(!kept.contains("LAST"), "the cap dropped the end");
    let line = after_fence(&out.content).expect("a line after the fence");
    assert!(line.contains(path.as_str()), "{line}");
    assert!(!line.contains("whole"), "{line}");
    let fits = "console.log('first'); return 'x'.repeat(100000)";
    let out = run_in(&code_over(Tools::new(), &[]), fits, json!({}), &c).await;
    let whole = after_fence(&out.content).expect("a line after the fence");
    assert!(whole.contains("whole"), "{whole}");
}
