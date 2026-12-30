//! Grep (ripgrep) and Glob, the two search tools ([`GrepTool`], [`GlobTool`]),
//! both through the workspace.
//!
//! rg respects .gitignore natively and runs through
//! [`Workspace::run`](haest_core::workspace::Workspace::run); Glob walks the
//! workspace `Fs` (`fs_walk.rs`) and skips node_modules/.git explicitly.
//! The rg argv uses only flags the real rg and a sandbox's rg both accept.
//! Nothing the model sends can be read as a flag: the pattern sits behind `-e`,
//! `--glob`/`--type` take the next argument as their value, and a target that
//! starts with `-` gets `./`.

mod glob;
mod lines;
mod structured;

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    tool::{
        JsonMap, TRUNCATE_CHARS, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_count,
        opt_str, req_str,
    },
    workspace::{EXIT_NOT_FOUND, ExecOptions},
};
use serde_json::{Value, json};

pub use glob::GlobTool;

use lines::{Answer, answer, kept_lines, unreadable_note};
use structured::{Mode, Search};

use crate::{canonical::pick, program::PROGRAM_CHARS};

const GREP_TIMEOUT: Duration = Duration::from_secs(60);
/// A Grep match (or rg's error line) longer than this is cut: a minified file
/// would otherwise fill the answer with one line.
const GREP_MAX_LINE_CHARS: usize = 500;

const BOOL_FLAGS: [(&str, &[&str]); 3] = [
    ("-i", &["-i"]),
    ("-o", &["-o"]),
    ("multiline", &["-U", "--multiline-dotall"]),
];
const VALUE_FLAGS: [(&str, &str); 2] = [("glob", "--glob"), ("type", "--type")];

/// The call's `output_mode`.
fn mode(input: &JsonMap) -> Result<Mode, ToolError> {
    Mode::of(opt_str(input, "output_mode")?.unwrap_or("files_with_matches")).ok_or_else(|| {
        ToolError::Input("output_mode must be content, files_with_matches or count".into())
    })
}

/// The context window this call asks for, (before, after): content mode
/// only. `context` sets both; `-C` overrides it, `-B`/`-A` override their
/// own direction (Claude Code's Grep shape, T94 S7).
fn context_window(input: &JsonMap, mode: Mode) -> Result<(u64, u64), ToolError> {
    if mode != Mode::Content {
        return Ok((0, 0));
    }
    let both = opt_count(input, "-C")?
        .or(opt_count(input, "context")?)
        .unwrap_or(0);
    let before = opt_count(input, "-B")?.unwrap_or(both);
    let after = opt_count(input, "-A")?.unwrap_or(both);
    Ok((before, after))
}

/// The rg flags this call asks for (everything but the pattern and the target).
fn rg_args(input: &JsonMap) -> Result<Vec<String>, ToolError> {
    let mode = mode(input)?;
    let mut args = vec![mode.flag().to_string()];
    for (key, flags) in BOOL_FLAGS {
        if opt_bool(input, key)? {
            args.extend(flags.iter().map(|f| f.to_string()));
        }
    }
    for (key, flag) in VALUE_FLAGS {
        if let Some(v) = opt_str(input, key)? {
            args.extend([flag.to_string(), v.to_string()]);
        }
    }
    let (before, after) = context_window(input, mode)?;
    if before != 0 {
        args.extend(["-B".to_string(), before.to_string()]);
    }
    if after != 0 {
        args.extend(["-A".to_string(), after.to_string()]);
    }
    if mode != Mode::Content {
        // `-o` (only matching) is a content-mode flag here: in the other
        // modes rg's counts/listings would stop meaning what the answer
        // says. It is accepted and ignored there.
        args.retain(|a| a != "-o");
    }
    Ok(args)
}

/// The search target as an argument rg can only read as a path. rg reads one that
/// starts with `-` as a flag (`--pre=sh` runs every file under cwd as a script, and
/// Grep is read-only, so no approval stands in the way) and a bare `-` as stdin,
/// after `--` too; `./` in front names the same file.
fn target_arg(target: &str) -> String {
    if target.starts_with('-') {
        format!("./{target}")
    } else {
        target.to_string()
    }
}

/// The Grep tool (`Grep`, kind `text.search`, read-only): ripgrep over the
/// workspace's files.
///
/// It runs `rg` through the workspace ([`Workspace::run`](haest_core::workspace::Workspace::run)),
/// in the context's `cwd`, with a 60 s timeout: the real disk needs an `rg` on
/// the host's `PATH`, the sandbox has its own. With no `rg` (exit 127) the
/// model is told to use Bash with grep instead.
///
/// Input: `pattern` (a regex), and optional `path`, `glob`, `type`,
/// `output_mode` (`files_with_matches`, the default; `content` with line
/// numbers; `count`), `-i` (case-insensitive), `context` and `-A`/`-B`/`-C`
/// (lines of context, content mode), `-n` (line numbers), `-o` (only the
/// matching part, content mode), `multiline` and `head_limit` (lines of
/// output). Lines over 500 characters
/// are cut, and the whole answer is kept to haest-core's [`TRUNCATE_CHARS`].
/// Files rg could not
/// read are named in a closing note; a search with no match says so.
///
/// A caller that reads results as data (a Code program) gets the same lines
/// as [`ToolOutput::structured`], one shape per mode: `{ files }`,
/// `{ matches: [{ path, line, text }] }` (the matching lines, no context
/// lines) or `{ counts: [{ path, count }] }`, each with `truncated` when a
/// cap left some out (`head_limit` is the caller's own: what it asked for is
/// whole). Its paths are absolute, as Glob's are, where the
/// text keeps rg's own. Of a line the answer clipped the data holds the
/// start, without the text's note that it was cut, and `truncated` says so;
/// it says so as well when rg could not
/// read some files, as the text's closing note does. A path holding `:<digits>:` can be read wrong there;
/// the text is rg's own. A program's call ([`ToolContext::is_program`])
/// keeps whole lines and holds the answer to 4 MiB, not to the model's size;
/// past that it ends at a line, the lines from the first on.
/// The data holds nothing the text does not show, so a `tool.after` hook
/// that reads the text has read it all: of the model's answer over its
/// size, whose text keeps both ends, the data holds the matches of the first.
#[derive(Debug, Default, Clone)]
#[non_exhaustive]
pub struct GrepTool;

impl GrepTool {
    /// The Grep tool.
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl Tool for GrepTool {
    fn name(&self) -> &str {
        "Grep"
    }
    fn kind(&self) -> &str {
        "text.search"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "Search file contents with ripgrep (regex). output_mode: \"files_with_matches\" (default), \"content\" (matching lines with line numbers), or \"count\". Filter with glob (e.g. \"*.ts\") or type (e.g. \"py\").".into()
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use Grep to search file contents.".into())
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {"type": "string", "description": "Regular expression (ripgrep syntax)"},
                "path": {"type": "string", "description": "File or directory to search (default: working directory)"},
                "glob": {"type": "string", "description": "Only search files matching this glob"},
                "type": {"type": "string", "description": "ripgrep file type, e.g. ts, py, rust"},
                "output_mode": {"type": "string", "enum": ["content", "files_with_matches", "count"]},
                "-i": {"type": "boolean", "description": "Case-insensitive search"},
                "-n": {"type": "boolean", "description": "Show line numbers (content mode always does)"},
                "-o": {"type": "boolean", "description": "Print only the matched part (content mode)"},
                "-A": {"type": "integer", "description": "Lines of context after each match (content mode)"},
                "-B": {"type": "integer", "description": "Lines of context before each match (content mode)"},
                "-C": {"type": "integer", "description": "Lines of context around each match (content mode)"},
                "context": {"type": "integer", "description": "Lines of context around matches (content mode); -C/-A/-B override it"},
                "multiline": {"type": "boolean", "description": "Let patterns span lines"},
                "head_limit": {"type": "integer", "description": "Return only the first N lines of output"}
            },
            "required": ["pattern"]
        })
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(
            input,
            &[
                ("pattern", "pattern"),
                ("path", "path"),
                ("glob", "glob"),
                ("caseInsensitive", "-i"),
                ("contextAfter", "-A"),
                ("contextBefore", "-B"),
                ("lineNumbers", "-n"),
                ("onlyMatching", "-o"),
                ("contextLines", "context"),
                ("contextLines", "-C"),
                ("outputMode", "output_mode"),
                ("headLimit", "head_limit"),
            ],
        )
    }
    fn output_schema(&self) -> Option<Value> {
        Some(structured::schema())
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        if input.contains_key("case_insensitive") {
            return Err(ToolError::Input(
                "case_insensitive is retired: use \"-i\" (boolean) instead".into(),
            ));
        }
        let pattern = req_str(&input, "pattern")?;
        // Passed as given: rg resolves a relative target against cwd and then prints
        // cwd-relative paths, which is what the model should see.
        let target = target_arg(opt_str(&input, "path")?.unwrap_or("."));
        let head = opt_count(&input, "head_limit")?;
        let offset = opt_count(&input, "offset")?;
        let mode = mode(&input)?;
        let search = Search {
            mode,
            target: &target,
            cwd: ctx.cwd(),
            context: context_window(&input, mode)? != (0, 0),
        };
        let mut argv = vec!["rg".to_string()];
        argv.extend(rg_args(&input)?);
        argv.extend(["-e".into(), pattern.into(), target.clone()]);
        let opts = ExecOptions::new(ctx.cwd(), GREP_TIMEOUT).with_cancel(ctx.cancel().clone());
        let r = ctx.workspace().run(&argv, opts).await;
        if r.exit_code == EXIT_NOT_FOUND {
            return Err(ToolError::Input(
                "ripgrep (rg) is not installed on this host; use Bash with grep instead".into(),
            ));
        }
        let stderr = r.stderr.trim();
        // Exit 1 is "no match" -- unless rg also complained (a sandbox's rg exits 1 on a bad flag).
        if r.exit_code == 1 && stderr.is_empty() {
            return Ok(ToolOutput::text("No matches found").with_structured(mode.empty()));
        }
        // Exit 2 with output: rg searched what it could and says why the rest failed.
        let partial = r.exit_code == 2 && !r.stdout.trim().is_empty();
        if r.exit_code != 0 && !partial {
            let why = if stderr.is_empty() {
                format!("exit {}", r.exit_code)
            } else {
                stderr.to_string()
            };
            return Err(ToolError::Input(format!("ripgrep failed: {why}")));
        }
        // A program's call goes into no context: whole lines, and its own size.
        let (line_chars, size) = if ctx.is_program() {
            (usize::MAX, PROGRAM_CHARS)
        } else {
            (GREP_MAX_LINE_CHARS, TRUNCATE_CHARS)
        };
        let kept = kept_lines(&r.stdout, head, offset, line_chars);
        // The data holds nothing the text does not show, so a `tool.after`
        // hook that reads the text has read all a caller gets: the lines
        // the text shows whole.
        let Answer {
            mut text,
            shown,
            cut,
        } = answer(&kept, size, ctx.is_program());
        if partial {
            text.push_str(&unreadable_note(stderr));
        }
        // A clipped line is a match the data holds only the start of, and
        // a file rg could not read is matches it does not hold at all.
        let missing = cut || kept.clipped() || partial;
        let data = structured::data(search, &kept.lines[..shown], missing, size);
        Ok(ToolOutput::text(text).with_structured(data))
    }
}

#[cfg(test)]
mod tests;
