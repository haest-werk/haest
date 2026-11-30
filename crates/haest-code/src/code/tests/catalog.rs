//! What the model reads about the callable tools: the catalog in Code's
//! description, `describe()` and `TOOL_NAMES` inside a run.

use haest_core::{ToolRef, Tools, tool::Tool};
use haest_tools::ReadTool;
use serde_json::json;

use super::{builtins, code_over, returned, run};
use crate::testkit::Probe;

/// The description's tool list: the lines a Code tool over no tools does
/// not have.
fn catalog(description: &str) -> Vec<String> {
    let bare = code_over(Tools::new(), &[]).description();
    let bare: Vec<&str> = bare.lines().collect();
    description
        .lines()
        .filter(|l| !bare.contains(l))
        .map(String::from)
        .collect()
}

#[test]
fn the_description_lists_a_signature_per_callable_tool_and_nothing_else() {
    let code = code_over(builtins(), &[]);
    let lines = catalog(&code.description());
    let names: Vec<&str> = lines
        .iter()
        .map(|l| l.split('(').next().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["Read", "Write", "Edit", "Grep", "Glob"],
        "Bash is not allowed"
    );
    let read = &lines[0];
    assert!(read.contains("file_path: string"), "{read}");
    assert!(
        read.contains("totalLines: number"),
        "the result type: {read}"
    );
    assert_eq!(
        code.description(),
        code_over(builtins(), &[]).description(),
        "same tools, same bytes"
    );
}

#[test]
fn a_catalog_past_its_budget_still_names_every_tool() {
    let many: Vec<ToolRef> = (0..60)
        .map(|i| ToolRef::new(Probe::new(&format!("mcp__s__t{i:02}"), true, 0)))
        .collect();
    let code = code_over(Tools::from(many), &[]).with_catalog_tokens(400);
    let lines = catalog(&code.description());
    let last = lines.last().expect("a last line");
    let shown = lines.len() - 1;
    assert!(
        last.starts_with(&format!("+{} more: ", 60 - shown)),
        "{last}"
    );
    assert!(last.contains("mcp__s__t59"), "{last}");
}

#[tokio::test]
async fn describe_and_tool_names_answer_inside_a_run() {
    let tools = Tools::from_iter([ToolRef::new(ReadTool::default())]);
    let out = run(
        &code_over(tools, &[]),
        "let refused = ''
         try { describe('Nope') } catch (e) { refused = e.message }
         return { read: describe('Read'), both: describe(['Read']), names: TOOL_NAMES, refused }",
    )
    .await;
    let v = returned(&out).expect("a value");
    let read = v["read"].as_str().unwrap_or_default();
    assert!(read.contains("file_path: string;"), "{read}");
    // What a program reads: its call is not held to the model's caps.
    assert!(
        read.starts_with(&ReadTool::default().program_description()),
        "{read}"
    );
    assert_eq!(v["both"], v["read"]);
    assert_eq!(v["names"], json!(["Read"]));
    assert!(
        v["refused"].as_str().unwrap_or_default().contains("Nope"),
        "{v}"
    );
}
