//! A JSON Schema as a TypeScript type: what a Code program reads to call a
//! tool right ([`super::Shape`]).

use serde_json::{Map, Value};

use super::doc::{field_doc, inline_doc};

/// How much of a schema to spell out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    /// One line: an object nested deeper than `depth` objects reads `{…}`, and
    /// a short field description rides inline as `/* … */`.
    Line { depth: usize },
    /// The whole type, a field a line, each under a doc comment with its
    /// description and constraints.
    Decl,
}

impl Style {
    /// The most schemas one rendering spells out. A schema is a server's
    /// to write, and `$ref`s to shared definitions grow it without bound
    /// (22 definitions that each name the next twice are four million
    /// fields): past this, a type reads `unknown` and an object's other
    /// fields `…`.
    fn nodes(self) -> usize {
        match self {
            Self::Line { .. } => 200,
            Self::Decl => 2_000,
        }
    }
}

/// The most `$ref`s followed one inside another: a longer chain reads
/// `unknown` where it would run the stack out.
const REF_DEPTH: usize = 16;

/// One schema's rendering: its root (where a local `$ref` points), the
/// `$ref`s being expanded, so one met again inside itself is a cycle, and
/// how many schemas it may still spell out.
pub(super) struct Ts<'a> {
    root: &'a Value,
    style: Style,
    open: Vec<&'a str>,
    left: usize,
}

impl<'a> Ts<'a> {
    pub(super) fn new(root: &'a Value, style: Style) -> Self {
        Self {
            root,
            style,
            open: Vec::new(),
            left: style.nodes(),
        }
    }

    /// The root schema as a type.
    pub(super) fn root(&mut self) -> String {
        let root = self.root;
        self.ty(root, 0, 0)
    }

    /// `s` as a type, `level` objects deep, its lines (in [`Style::Decl`])
    /// indented `indent` steps.
    fn ty(&mut self, s: &'a Value, level: usize, indent: usize) -> String {
        if self.left == 0 {
            return "unknown".into();
        }
        self.left -= 1;
        let Value::Object(m) = s else {
            // `true`, or no schema at all: anything goes.
            return "unknown".into();
        };
        if let Some(r) = m.get("$ref").and_then(Value::as_str) {
            return self.reference(r, level, indent);
        }
        if let Some(c) = m.get("const") {
            return literal(c);
        }
        if let Some(Value::Array(e)) = m.get("enum") {
            return union(e.iter().map(literal).collect());
        }
        if let Some(combined) = self.combined(m, level, indent) {
            return combined;
        }
        match m.get("type") {
            Some(Value::String(t)) => self.typed(t, m, level, indent),
            Some(Value::Array(types)) => {
                let mut parts = Vec::new();
                for t in types.iter().filter_map(Value::as_str) {
                    parts.push(self.typed(t, m, level, indent));
                }
                union(parts)
            }
            _ if m.contains_key("properties") => self.object(m, level, indent),
            _ if m.contains_key("items") => self.typed("array", m, level, indent),
            _ => "unknown".into(),
        }
    }

    /// `m`'s `anyOf` / `oneOf` / `allOf` as a type, None when it has none.
    /// Alternatives alone are their union. Beside properties of its own (a
    /// base it extends, "one of these two is required"), the object is
    /// joined with what they add: `{ a?: string } & { b?: number }`.
    fn combined(
        &mut self,
        m: &'a Map<String, Value>,
        level: usize,
        indent: usize,
    ) -> Option<String> {
        let list = |key: &str| match m.get(key) {
            Some(Value::Array(schemas)) => Some(schemas),
            _ => None,
        };
        let (alts, all) = (list("anyOf").or_else(|| list("oneOf")), list("allOf"));
        if alts.is_none() && all.is_none() {
            return None;
        }
        let own = matches!(m.get("properties"), Some(Value::Object(p)) if !p.is_empty());
        let mut parts = Vec::new();
        if own {
            parts.push(self.object(m, level, indent));
        }
        if let Some(alts) = alts {
            let mut each = Vec::new();
            for a in alts {
                each.push(self.ty(a, level, indent));
            }
            let alts = union(each);
            if !own {
                return Some(alts);
            }
            parts.push(alts);
        }
        for a in all.into_iter().flatten() {
            parts.push(self.ty(a, level, indent));
        }
        // `X & unknown` is X: a part that says nothing of the shape (only
        // which fields it requires) adds nothing to it.
        parts.retain(|p| p != "unknown");
        Some(match parts.len() {
            0 => "unknown".into(),
            1 => parts.remove(0),
            _ => parts
                .into_iter()
                .map(grouped)
                .collect::<Vec<_>>()
                .join(" & "),
        })
    }

    fn typed(&mut self, t: &str, m: &'a Map<String, Value>, level: usize, indent: usize) -> String {
        match t {
            "string" => "string".into(),
            "number" | "integer" => "number".into(),
            "boolean" => "boolean".into(),
            "null" => "null".into(),
            "object" => self.object(m, level, indent),
            "array" => match m.get("items") {
                Some(Value::Array(tuple)) => {
                    let mut parts = Vec::new();
                    for item in tuple {
                        parts.push(self.ty(item, level, indent));
                    }
                    format!("[{}]", parts.join(", "))
                }
                Some(item) => format!("{}[]", grouped(self.ty(item, level, indent))),
                None => "unknown[]".into(),
            },
            _ => "unknown".into(),
        }
    }

    /// A local `$ref` (`#/...`) as the schema it points at; any other, a
    /// cycle, or one more than [`REF_DEPTH`] references deep is `unknown`.
    fn reference(&mut self, r: &'a str, level: usize, indent: usize) -> String {
        let Some(pointer) = r.strip_prefix('#') else {
            return "unknown".into();
        };
        if self.open.contains(&r) || self.open.len() >= REF_DEPTH {
            return "unknown".into();
        }
        let Some(target) = self.root.pointer(pointer) else {
            return "unknown".into();
        };
        self.open.push(r);
        let t = self.ty(target, level, indent);
        self.open.pop();
        t
    }

    fn object(&mut self, m: &'a Map<String, Value>, level: usize, indent: usize) -> String {
        let props = match m.get("properties") {
            Some(Value::Object(p)) if !p.is_empty() => p,
            _ => {
                return match m.get("additionalProperties") {
                    Some(extra @ Value::Object(_)) => {
                        format!("Record<string, {}>", self.ty(extra, level + 1, indent))
                    }
                    _ if level == 0 => "{}".into(),
                    _ => "Record<string, unknown>".into(),
                };
            }
        };
        if let Style::Line { depth } = self.style
            && level > depth
        {
            return "{…}".into();
        }
        let required: Vec<&str> = match m.get("required") {
            Some(Value::Array(r)) => r.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if self.left == 0 {
            return "{…}".into();
        }
        // A field, and the schema its doc comes from; `…` for the fields
        // the rendering has no room left for.
        let mut fields: Vec<(String, Option<&Value>)> = Vec::new();
        for (name, prop) in ordered(props, &required) {
            if self.left == 0 {
                fields.push(("…".into(), None));
                break;
            }
            let optional = if required.contains(&name) { "" } else { "?" };
            let ty = self.ty(prop, level + 1, indent + 1);
            fields.push((format!("{}{optional}: {ty}", key(name)), Some(prop)));
        }
        match self.style {
            Style::Line { .. } => {
                let fields: Vec<String> = fields
                    .into_iter()
                    .map(|(f, prop)| match prop.and_then(inline_doc) {
                        Some(doc) => format!("{f} /* {doc} */"),
                        None => f,
                    })
                    .collect();
                format!("{{ {} }}", fields.join("; "))
            }
            Style::Decl => {
                let pad = "  ".repeat(indent + 1);
                let mut out = String::from("{\n");
                for (f, prop) in fields {
                    if let Some(doc) = prop.and_then(field_doc) {
                        out.push_str(&format!("{pad}/** {doc} */\n"));
                    }
                    let end = if prop.is_some() { ";" } else { "" };
                    out.push_str(&format!("{pad}{f}{end}\n"));
                }
                out.push_str(&"  ".repeat(indent));
                out.push('}');
                out
            }
        }
    }
}

/// The properties, the required ones first in `required`'s order, then the
/// rest by name: the same order whether or not the JSON map keeps its keys'.
fn ordered<'a>(props: &'a Map<String, Value>, required: &[&str]) -> Vec<(&'a str, &'a Value)> {
    let mut out: Vec<(&str, &Value)> = required
        .iter()
        .filter_map(|r| props.get_key_value(*r).map(|(k, v)| (k.as_str(), v)))
        .collect();
    let mut rest: Vec<(&str, &Value)> = props
        .iter()
        .map(|(k, v)| (k.as_str(), v))
        .filter(|(k, _)| !required.contains(k))
        .collect();
    rest.sort_by_key(|(k, _)| *k);
    out.extend(rest);
    out
}

/// A property name as TypeScript writes it: bare when it is an identifier.
fn key(name: &str) -> String {
    let mut chars = name.chars();
    let ident = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident {
        name.into()
    } else {
        literal(&Value::from(name))
    }
}

fn literal(v: &Value) -> String {
    v.to_string()
}

/// The distinct parts as one union; none is `unknown`.
fn union(parts: Vec<String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for p in parts {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    if seen.is_empty() {
        "unknown".into()
    } else {
        seen.join(" | ")
    }
}

/// `t` in parentheses when a `|` or `&` joins it at its top level, so `[]`
/// or `&` after it binds to the whole.
fn grouped(t: String) -> String {
    let mut depth = 0i32;
    let mut quoted = false;
    let mut escaped = false;
    for c in t.chars() {
        if quoted {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => quoted = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '{' | '[' | '(' | '<' => depth += 1,
            '}' | ']' | ')' | '>' => depth -= 1,
            '|' | '&' if depth == 0 => return format!("({t})"),
            _ => {}
        }
    }
    t
}
