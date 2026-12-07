//! Glob: files by pattern, walked over the workspace `Fs` (`fs_walk.rs`).

use async_trait::async_trait;
use haest_core::tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_str, req_str};
use serde_json::{Value, json};

use crate::{
    canonical::pick,
    fs_walk::{WALK_LIMIT, glob_fs},
    program::PROGRAM_GLOB_PATHS,
};

const GLOB_LIMIT: usize = 200;

/// The Glob tool (`Glob`, kind `file.glob`, read-only): files by glob pattern,
/// newest first.
///
/// Input: `pattern` (`src/**/*.ts`) and an optional `path` to search from
/// (default: the context's `cwd`). It returns absolute paths, at most 200 with
/// a count of the rest, and says so when the walk stopped at 100,000 entries
/// or could not read a directory.
/// node_modules and .git are skipped; a cancelled call returns what it found
/// so far.
///
/// A caller that reads results as data (a Code program) gets
/// `{ files, truncated }` ([`ToolOutput::structured`]): the same paths, and
/// whether more matched, or may have, than are listed. A program's call
/// ([`ToolContext::is_program`]) lists up to 10,000.
///
/// The pattern language is Bun's glob: `*` stops at `/`,
/// `**` crosses directories, `?`, `[...]`, `{a,b}`, dot files match, case
/// matters, and a leading `!` negates the whole pattern.
#[derive(Debug, Default, Clone)]
#[non_exhaustive]
pub struct GlobTool;

impl GlobTool {
    /// The Glob tool.
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for GlobTool {
    fn name(&self) -> &str {
        "Glob"
    }
    fn kind(&self) -> &str {
        "file.glob"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "Find files by glob pattern (e.g. \"src/**/*.ts\"). Returns paths sorted by modification time, newest first, capped at 200. Skips node_modules and .git.".into()
    }
    fn program_description(&self) -> String {
        format!(
            "Find files by glob pattern (e.g. \"src/**/*.ts\"). Returns absolute paths sorted by modification time, newest first: up to {PROGRAM_GLOB_PATHS}, with truncated set when more matched. Skips node_modules and .git."
        )
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use Glob to find files by name.".into())
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {"type": "string", "description": "Glob pattern"},
                "path": {"type": "string", "description": "Directory to search from (default: working directory)"}
            },
            "required": ["pattern"]
        })
    }
    fn output_schema(&self) -> Option<Value> {
        Some(json!({
            "type": "object",
            "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "description": "Absolute paths, newest first"},
                "truncated": {"type": "boolean", "description": "More files matched than are listed, or a directory could not be read"}
            },
            "required": ["files", "truncated"]
        }))
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(input, &[("pattern", "pattern"), ("cwd", "path")])
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let pattern = req_str(&input, "pattern")?;
        let base = ctx.resolve(opt_str(&input, "path")?.unwrap_or("."));
        let fs = ctx.workspace().fs();
        let mut found = glob_fs(fs.as_ref(), &base, pattern, ctx.cancel())
            .await
            .map_err(ToolError::Input)?;
        // Newest first; stable, so equal times keep walk order.
        found.hits.sort_by_key(|h| std::cmp::Reverse(h.mtime));
        let total = found.hits.len();
        let limit = if ctx.is_program() {
            PROGRAM_GLOB_PATHS
        } else {
            GLOB_LIMIT
        };
        let shown: Vec<String> = found
            .hits
            .iter()
            .take(limit)
            .map(|h| h.path.display().to_string())
            .collect();
        let more = if total > limit {
            format!("\n[{} more; narrow the pattern]", total - limit)
        } else {
            String::new()
        };
        let cap = if found.capped {
            format!("\n[stopped after visiting {WALK_LIMIT} entries; narrow the path or pattern]")
        } else {
            String::new()
        };
        let unreadable = match (found.unreadable.count, &found.unreadable.first) {
            (0, _) | (_, None) => String::new(),
            (1, Some(first)) => {
                format!(
                    "\n[could not read {}: what is under it is not listed]",
                    first.display()
                )
            }
            // "and 1 more", as `more` above says it: no plural to get wrong.
            (n, Some(first)) => format!(
                "\n[could not read {} and {} more: what is under them is not listed]",
                first.display(),
                n - 1
            ),
        };
        let text = if shown.is_empty() {
            format!("No files found{cap}{unreadable}")
        } else {
            format!("{}{more}{cap}{unreadable}", shown.join("\n"))
        };
        let truncated = total > limit || found.capped || found.unreadable.count > 0;
        Ok(ToolOutput::text(text).with_structured(json!({"files": shown, "truncated": truncated})))
    }
}
