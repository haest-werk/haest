//! One callable tool as a program reads it: its signature line and its
//! declaration.

use haest_core::tool::Tool;
use serde_json::Value;

use super::ts::{Style, Ts, is_identifier};

/// The longest summary a signature line carries.
const SUMMARY_CHARS: usize = 120;
/// How many objects deep a signature line spells a result out; deeper reads
/// `{…}`. Every built-in tool's result is whole in it.
const RESULT_DEPTH: usize = 3;

/// One callable tool as a program sees it: what it says of itself, taken
/// once, so `describe()` answers on the engine's thread without the tool.
#[derive(Debug, Clone)]
pub(crate) struct Shape {
    pub(super) name: String,
    pub(super) description: String,
    /// The input schema a call is held to ([`fit`](Self::fit)).
    pub(super) parameters: Value,
    /// The input schema a program reads: the tool's own for programs.
    pub(super) shown: Value,
    pub(super) output: Option<Value>,
}

impl Shape {
    pub(crate) fn of(t: &dyn Tool) -> Self {
        let shown = t.program_parameters();
        Self {
            name: t.name().to_string(),
            description: t.program_description(),
            parameters: with_program_fields(t.parameters(), &shown),
            shown,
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

/// The model's input schema `params`, and every field the program's
/// (`shown`) names that it does not: one only a program passes (Agent's
/// `schema`) is a field a program's call may carry. A field the program's
/// leaves out stays: a call that carries it is taken as before.
fn with_program_fields(mut params: Value, shown: &Value) -> Value {
    let program = shown.get("properties").and_then(Value::as_object);
    let model = params.get_mut("properties").and_then(Value::as_object_mut);
    if let (Some(program), Some(model)) = (program, model) {
        for (name, field) in program {
            if !model.contains_key(name) {
                model.insert(name.clone(), field.clone());
            }
        }
    }
    params
}

/// The first sentence of a description, on one line, held to [`SUMMARY_CHARS`].
pub(super) fn summary(description: &str) -> String {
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
