//! What a Code program reads about the tools it may call: a TypeScript
//! signature line per tool in the Code tool's description (the catalog), and
//! a tool's whole declaration from `describe()`.

mod doc;
mod fit;
mod input;
#[cfg(test)]
mod tests;
mod ts;
mod unlisted;
mod wrong;

use haest_core::{Tools, tool::Tool};
use serde_json::Value;

use ts::{Style, Ts, is_identifier};
pub use unlisted::UnlistedTools;
pub(crate) use unlisted::unlisted_section;

/// The catalog's default budget in the Code tool's description, in tokens
/// (about four characters each): [`CodeTool::with_catalog_tokens`](super::CodeTool::with_catalog_tokens).
pub const CATALOG_TOKENS: usize = 3_000;
const CHARS_PER_TOKEN: usize = 4;
/// The longest summary a signature line carries.
const SUMMARY_CHARS: usize = 120;
/// How many objects deep a signature line spells a result out; deeper reads
/// `{…}`. Every built-in tool's result is whole in it.
const RESULT_DEPTH: usize = 3;
/// An MCP tool's name starts so; the server's name follows, then `__`.
const MCP: &str = "mcp__";

/// One callable tool as a program sees it: what it says of itself, taken
/// once, so `describe()` answers on the engine's thread without the tool.
#[derive(Debug, Clone)]
pub(crate) struct Shape {
    name: String,
    description: String,
    /// The input schema a call is held to ([`fit`](Self::fit)).
    parameters: Value,
    /// The input schema a program reads: the tool's own for programs.
    shown: Value,
    output: Option<Value>,
}

impl Shape {
    pub(crate) fn of(t: &dyn Tool) -> Self {
        Self {
            name: t.name().to_string(),
            description: t.program_description(),
            parameters: t.parameters(),
            shown: t.program_parameters(),
            output: t.output_schema(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The call a program makes, less its arguments: `tools.Name`, or
    /// `tools["a-b"]` for a name that is no identifier, which cannot follow
    /// a dot (`tools.a-b()` is a subtraction).
    pub(crate) fn called(&self) -> String {
        if is_identifier(&self.name) {
            format!("tools.{}", self.name)
        } else {
            format!("tools[{}]", Value::from(self.name.as_str()))
        }
    }

    /// How its signature starts: its name, or the whole call when its name
    /// alone would not say how to call it.
    fn head(&self) -> String {
        if is_identifier(&self.name) {
            self.name.clone()
        } else {
            self.called()
        }
    }

    /// `?` when the tool takes no required field: `tools.X()` is a call.
    fn args_mark(&self) -> &'static str {
        match self.shown.get("required") {
            Some(Value::Array(r)) if !r.is_empty() => "",
            _ => "?",
        }
    }

    /// What `await tools.X()` resolves to: the output schema's type, or the text.
    fn result(&self, style: Style) -> String {
        self.output
            .as_ref()
            .map_or_else(|| "string".into(), |o| Ts::new(o, style).root())
    }

    /// The catalog's line: `Name(args: { a: string; b?: number }): Result  // summary`
    /// (`tools["a-b"](args: ...)` for a name that is no identifier).
    /// The input's objects nest one level, the result's [`RESULT_DEPTH`],
    /// then read `{…}`.
    pub(crate) fn line(&self) -> String {
        let args = Ts::new(&self.shown, Style::Line { depth: 1 }).root();
        let result = self.result(Style::Line {
            depth: RESULT_DEPTH,
        });
        let sig = format!(
            "{}(args{}: {args}): {result}",
            self.head(),
            self.args_mark()
        );
        match summary(&self.description) {
            s if s.is_empty() => sig,
            s => format!("{sig}  // {s}"),
        }
    }

    /// What `describe()` returns: the whole description, then the signature
    /// spelled out, every field under a comment with its description and
    /// constraints.
    pub(crate) fn declaration(&self) -> String {
        let args = Ts::new(&self.shown, Style::Decl).root();
        let result = self.result(Style::Decl);
        let sig = format!(
            "{}(args{}: {args}): {result}",
            self.head(),
            self.args_mark()
        );
        match self.description.trim() {
            "" => sig,
            d => format!("{d}\n\n{sig}"),
        }
    }
}

/// The first sentence of a description, on one line, held to [`SUMMARY_CHARS`].
fn summary(description: &str) -> String {
    let line = description.trim().lines().next().unwrap_or("").trim();
    let end = line
        .match_indices(". ")
        .map(|(i, _)| i)
        .find(|&i| {
            !["e.g", "i.e", "etc", "vs"]
                .iter()
                .any(|a| line[..i].ends_with(a))
        })
        .map_or(line.len(), |i| i + 1);
    let sentence = &line[..end];
    if sentence.chars().count() <= SUMMARY_CHARS {
        return sentence.to_string();
    }
    let head: String = sentence.chars().take(SUMMARY_CHARS).collect();
    let cut = head.rfind(' ').unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end())
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// The MCP server a tool's name says it comes from; "" for any other tool.
fn server(name: &str) -> &str {
    name.strip_prefix(MCP)
        .and_then(|rest| rest.split("__").next())
        .unwrap_or("")
}

/// The tools one Code run may call, as a program sees them, in their order,
/// and the names of the tools it may not.
#[derive(Debug, Default)]
pub(crate) struct Shapes {
    list: Vec<Shape>,
    /// Real tools outside what the host lets Code call.
    others: Vec<String>,
    /// Callable tools the catalog leaves out.
    unlisted: Vec<UnlistedTools>,
}

impl Shapes {
    /// `tools`, which a run may call, and `others`, the names of tools it
    /// may not.
    pub(crate) fn of(tools: &Tools, others: Vec<String>) -> Self {
        Self {
            list: tools.iter().map(|t| Shape::of(t.as_ref())).collect(),
            others,
            unlisted: Vec::new(),
        }
    }

    /// The callable tools `unlisted` matches leave the catalog.
    pub(crate) fn with_unlisted(mut self, unlisted: &[UnlistedTools]) -> Self {
        self.unlisted = unlisted.to_vec();
        self
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Shape> {
        self.list.iter().find(|s| s.name == name)
    }

    pub(crate) fn names(&self) -> Vec<&str> {
        self.list.iter().map(Shape::name).collect()
    }

    /// `describe(asked)`: `asked` is the guest's argument as JSON, a name or
    /// an array of them; the declarations, a blank line between two. A
    /// `prefix*` among them gives the signature lines of every callable tool
    /// it matches ([`describe_matching`](Self::describe_matching)).
    pub(crate) fn describe(&self, asked: &str) -> Result<String, String> {
        let names: Vec<String> = match serde_json::from_str::<Value>(asked) {
            Ok(Value::String(n)) => vec![n],
            Ok(Value::Array(a)) => a
                .into_iter()
                .map(|v| match v {
                    Value::String(s) => s,
                    other => other.to_string(),
                })
                .collect(),
            _ => return Err("describe() takes a tool's name or an array of names".into()),
        };
        let mut out = Vec::new();
        for n in &names {
            if n.ends_with('*') {
                out.push(self.describe_matching(n)?);
            } else {
                out.push(self.get(n).ok_or_else(|| self.refuse(n))?.declaration());
            }
        }
        Ok(out.join("\n\n"))
    }

    /// The order the catalog lists them in: the host's own tools as given,
    /// then the MCP tools grouped by server, servers and tools by name, so
    /// the order servers connected in never changes the bytes.
    fn ordered(&self) -> Vec<&Shape> {
        let (mut mcp, own): (Vec<&Shape>, Vec<&Shape>) =
            self.list.iter().partition(|s| s.name.starts_with(MCP));
        mcp.sort_by(|a, b| {
            server(&a.name)
                .cmp(server(&b.name))
                .then_with(|| a.name.cmp(&b.name))
        });
        own.into_iter().chain(mcp).collect()
    }

    /// What the catalog lists: [`ordered`](Self::ordered), less the unlisted.
    fn listed(&self) -> Vec<&Shape> {
        let mut listed = self.ordered();
        listed.retain(|s| !self.unlisted.iter().any(|u| u.matches(&s.name)));
        listed
    }

    /// A signature line a tool, within `tokens` (at four characters each).
    ///
    /// Over it, the last line says what was left out: `+N more: a, b
    /// (describe(name))`. Each line in order is kept when it still leaves
    /// room for that last line, else it goes there and the next is tried, so
    /// one line too big for the budget never hides the ones after it. When
    /// even the names do not fit, the last line only counts them: `+N more
    /// (describe(...))`. The same tools give the same bytes.
    pub(crate) fn catalog(&self, tokens: usize) -> String {
        let budget = budget(tokens);
        let listed = self.listed();
        let lines: Vec<String> = listed.iter().map(|s| s.line()).collect();
        if fits(
            lines
                .iter()
                .map(|l| line_cost(l))
                .fold(0, usize::saturating_add),
            budget,
        ) {
            return lines.join("\n");
        }
        let all_names: usize = listed.iter().map(|s| chars(s.name())).sum();
        let named = overflow_len(listed.len(), all_names, true) <= budget;
        if !named && overflow_len(listed.len(), 0, false) > budget {
            return overflow(&listed, false);
        }
        // What is not kept yet, the overflow line's: every line at first.
        let (mut rest, mut rest_names, mut used) = (listed.len(), all_names, 0_usize);
        let mut kept = vec![false; lines.len()];
        for (i, line) in lines.iter().enumerate() {
            let name = chars(listed[i].name());
            let last = overflow_len(rest - 1, rest_names - name, named);
            if used.saturating_add(line_cost(line)).saturating_add(last) <= budget {
                kept[i] = true;
                (rest, rest_names, used) = (rest - 1, rest_names - name, used + line_cost(line));
            }
        }
        let left: Vec<&Shape> = (listed.iter().zip(&kept))
            .filter_map(|(s, k)| (!k).then_some(*s))
            .collect();
        let mut out: Vec<&str> = (lines.iter().zip(&kept))
            .filter_map(|(l, k)| k.then_some(l.as_str()))
            .collect();
        let last = overflow(&left, named);
        out.push(&last);
        out.join("\n")
    }
}

/// The catalog's budget in characters, for `tokens`. Tokens whose
/// characters would overflow clamp to `usize::MAX`: no budget.
fn budget(tokens: usize) -> usize {
    tokens.saturating_mul(CHARS_PER_TOKEN)
}

/// A catalog line's cost: its characters and its newline.
fn line_cost(line: &str) -> usize {
    chars(line) + 1
}

/// Whether lines costing `cost` ([`line_cost`] each) fit `budget`
/// characters whole: the last one has no newline. A budget of `usize::MAX`
/// (no budget) holds every list.
fn fits(cost: usize, budget: usize) -> bool {
    cost <= budget.saturating_add(1)
}

const MORE: &str = " more";
const NAMED_TAIL: &str = " (describe(name))";
const COUNTED_TAIL: &str = " (describe(...))";

/// The catalog's last line, for the tools it left out.
fn overflow(rest: &[&Shape], named: bool) -> String {
    if named {
        let names: Vec<&str> = rest.iter().map(|s| s.name()).collect();
        format!("+{}{MORE}: {}{NAMED_TAIL}", rest.len(), names.join(", "))
    } else {
        format!("+{}{MORE}{COUNTED_TAIL}", rest.len())
    }
}

/// How long [`overflow`] is for `n` tools whose names have `names`
/// characters in all, without building it.
fn overflow_len(n: usize, names: usize, named: bool) -> usize {
    let head = 1 + n.to_string().len() + MORE.len();
    if named {
        head + ": ".len() + names + ", ".len() * n.saturating_sub(1) + NAMED_TAIL.len()
    } else {
        head + COUNTED_TAIL.len()
    }
}
