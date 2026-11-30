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
mod structured;

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    tool::{
        JsonMap, TRUNCATE_CHARS, Tool, ToolContext, ToolError, ToolOutput, opt_bool, opt_count,
        opt_str, req_str, truncate_middle,
    },
    workspace::{EXIT_NOT_FOUND, ExecOptions},
};
use serde_json::{Value, json};

pub use glob::GlobTool;

use structured::{Mode, Search};

use crate::{canonical::pick, program::PROGRAM_CHARS, read::clip_line};

const GREP_TIMEOUT: Duration = Duration::from_secs(60);
/// A Grep match (or rg's error line) longer than this is cut: a minified file
/// would otherwise fill the answer with one line.
const GREP_MAX_LINE_CHARS: usize = 500;

const BOOL_FLAGS: [(&str, &[&str]); 2] = [
    ("case_insensitive", &["-i"]),
    ("multiline", &["-U", "--multiline-dotall"]),
];
const VALUE_FLAGS: [(&str, &str); 2] = [("glob", "--glob"), ("type", "--type")];

/// The call's `output_mode`.
fn mode(input: &JsonMap) -> Result<Mode, ToolError> {
    Mode::of(opt_str(input, "output_mode")?.unwrap_or("files_with_matches")).ok_or_else(|| {
        ToolError::Input("output_mode must be content, files_with_matches or count".into())
    })
}

/// The lines of context this call asks for: content mode only.
fn context_lines(input: &JsonMap, mode: Mode) -> Result<u64, ToolError> {
    let n = opt_count(input, "context")?.unwrap_or(0);
    Ok(if mode == Mode::Content { n } else { 0 })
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
    let context = context_lines(input, mode)?;
    if context != 0 {
        args.extend(["-C".to_string(), context.to_string()]);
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
/// numbers; `count`), `case_insensitive`, `context` (lines, content mode),
/// `multiline` and `head_limit` (lines of output). Lines over 500 characters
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
/// text keeps rg's own. A match line the answer clipped is clipped in the
/// data too, and `truncated` says so; it says so as well when rg could not
/// read some files, as the text's closing note does. A path holding `:<digits>:` can be read wrong there;
/// the text is rg's own. A program's call ([`ToolContext::is_program`])
/// keeps whole lines and holds the answer to 4 MiB, not to the model's size.
/// The data holds nothing the text does not show, so a `tool.after` hook
/// that reads the text has read it all: of an answer over its size, whose
/// text keeps both ends, the data holds the matches of the first.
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
                "case_insensitive": {"type": "boolean"},
                "context": {"type": "number", "description": "Lines of context around matches (content mode)"},
                "multiline": {"type": "boolean", "description": "Let patterns span lines"},
                "head_limit": {"type": "number", "description": "Return only the first N lines of output"}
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
                ("caseInsensitive", "case_insensitive"),
                ("contextLines", "context"),
                ("outputMode", "output_mode"),
                ("headLimit", "head_limit"),
            ],
        )
    }
    fn output_schema(&self) -> Option<Value> {
        Some(structured::schema())
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let pattern = req_str(&input, "pattern")?;
        // Passed as given: rg resolves a relative target against cwd and then prints
        // cwd-relative paths, which is what the model should see.
        let target = target_arg(opt_str(&input, "path")?.unwrap_or("."));
        let head = opt_count(&input, "head_limit")?;
        let mode = mode(&input)?;
        let search = Search {
            mode,
            target: &target,
            cwd: ctx.cwd(),
            context: context_lines(&input, mode)? != 0,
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
        let Kept {
            lines: kept,
            all,
            clipped,
        } = kept_lines(&r.stdout, head, line_chars);
        let (mut text, cut) = format_matches(&kept, all, size);
        if partial {
            text.push_str(&unreadable_note(stderr));
        }
        // The data holds nothing the text does not show, so a `tool.after`
        // hook that reads the text has read all a caller gets: of a text
        // cut in the middle, the lines whole in its first half.
        let shown = if cut {
            whole_lines_within(&kept, size / 2)
        } else {
            kept.len()
        };
        // A clipped line is a match the data holds only the start of, and
        // a file rg could not read is matches it does not hold at all.
        let missing = cut || clipped || partial;
        let data = structured::data(search, &kept[..shown], missing, size);
        Ok(ToolOutput::text(text).with_structured(data))
    }
}

/// One line on what rg could not read: its first complaint and how many more.
fn unreadable_note(stderr: &str) -> String {
    let mut lines = stderr.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().map(|l| clip_line(l, GREP_MAX_LINE_CHARS));
    let more = match lines.count() {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    format!(
        "\n[some files could not be read: {}{more}]",
        first.unwrap_or_default()
    )
}

/// rg's lines as an answer keeps them.
struct Kept {
    /// The lines, ones over the line cap clipped, `head_limit` applied.
    lines: Vec<String>,
    /// How many lines there were in all.
    all: usize,
    /// One of the kept lines was clipped.
    clipped: bool,
}

/// rg's lines with ones over `line_chars` clipped and `head_limit` applied.
fn kept_lines(stdout: &str, head: Option<u64>, line_chars: usize) -> Kept {
    let all = stdout.split('\n').filter(|l| !l.is_empty());
    // No limit, or 0, is every line.
    let keep = head
        .and_then(|h| usize::try_from(h).ok())
        .filter(|h| *h > 0)
        .unwrap_or(usize::MAX);
    let mut clipped = false;
    let lines = (all.clone().take(keep))
        .map(|l| {
            let line = clip_line(l, line_chars);
            clipped |= matches!(line, std::borrow::Cow::Owned(_));
            line.into_owned()
        })
        .collect();
    Kept {
        lines,
        all: all.count(),
        clipped,
    }
}

/// The kept lines, a note on how many more there were, the whole held to
/// `size` characters; and whether that cut it.
fn format_matches(kept: &[String], all: usize, size: usize) -> (String, bool) {
    let more = if kept.len() < all {
        format!("\n[{} more lines]", all - kept.len())
    } else {
        String::new()
    };
    truncate_middle(&(kept.join("\n") + &more), size)
}

/// How many of `lines`, joined by newlines, end within the first `chars`
/// characters.
fn whole_lines_within(lines: &[String], chars: usize) -> usize {
    let mut end = 0;
    lines
        .iter()
        .take_while(|l| {
            end += l.chars().count();
            let whole = end <= chars;
            end += 1;
            whole
        })
        .count()
}

#[cfg(test)]
mod tests;
