//! A tool's signature as a program reads it, and the catalog's budget.
//! What a wrong call is told is in [`wrong`].

mod bounds;
mod catalog;
mod combined;
mod input;
mod wrong;

use serde_json::{Value, json};

use super::{Shape, Shapes, shape::summary};

fn shape(name: &str, description: &str, parameters: Value, output: Option<Value>) -> Shape {
    Shape {
        name: name.into(),
        description: description.into(),
        shown: parameters.clone(),
        parameters,
        output,
    }
}

/// The signature part of a line, its summary comment cut off.
fn sig(s: &Shape) -> String {
    let line = s.line();
    line.split("  // ").next().unwrap_or_default().to_string()
}

/// The type `text` (a signature line, a declaration) gives the field
/// `name`: what follows the name, up to the next field or the end of the
/// object it is in.
fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let names = [format!("{name}?: "), format!("{name}: ")];
    let found = (names.iter()).find_map(|n| text.find(n.as_str()).map(|at| at + n.len()));
    let Some(start) = found else {
        return "";
    };
    let rest = &text[start..];
    let mut depth = 0usize;
    for (at, c) in rest.char_indices() {
        match c {
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' | ';' if depth == 0 => return rest[..at].trim_end(),
            '}' | ']' | ')' => depth -= 1,
            _ => {}
        }
    }
    rest
}

#[test]
fn a_line_spells_each_field_as_typescript() {
    let params = json!({
        "type": "object",
        "properties": {
            "pattern": {"type": "string", "description": "Regex to find"},
            "mode": {"type": "string", "enum": ["files", "lines"]},
            "head": {"type": "integer"},
            "globs": {"type": "array", "items": {"type": "string"}},
            "kinds": {"type": "array", "items": {"enum": ["a", "b"]}},
            "near": {"type": ["number", "null"]},
            "page": {
                "type": "object",
                "properties": {
                    "size": {"type": "number"},
                    "deeper": {"type": "object", "properties": {"x": {"type": "string"}}}
                },
                "required": ["size"]
            },
            "-i": {"type": "boolean", "description": "A description far too long to ride along inline"}
        },
        "required": ["pattern"]
    });
    let s = shape("Find", "Find text. Then more.", params, None);
    let line = sig(&s);
    // Each field as TypeScript: an optional one marked, an enum as its
    // literals, an array of its items, a name that is no identifier quoted,
    // an object one level in and `{…}` deeper.
    for field in [
        "pattern: string",
        r#""-i"?: boolean"#,
        "globs?: string[]",
        "head?: number",
        r#"kinds?: ("a" | "b")[]"#,
        r#"mode?: "files" | "lines""#,
        "near?: number | null",
        "page?: { size: number; deeper?: {…} }",
    ] {
        assert!(line.contains(field), "{field} is not in: {line}");
    }
    let at = |field: &str| line.find(field).unwrap_or(usize::MAX);
    assert!(
        ["-i", "globs", "head", "kinds", "mode", "near", "page"]
            .iter()
            .all(|optional| at("pattern") < at(optional)),
        "the required field first: {line}"
    );
    // A short description rides along; a long one waits for describe().
    assert!(line.contains("Regex to find"), "{line}");
    assert!(!line.contains("far too long"), "{line}");
    assert!(
        line.starts_with("Find(") && line.ends_with("string"),
        "{line}"
    );
    // The summary is the description's first sentence.
    let summary = s.line().replace(&line, "");
    assert!(summary.contains("Find text."), "{summary}");
    assert!(!summary.contains("Then more"), "{summary}");
}

#[test]
fn no_required_field_makes_the_args_optional() {
    let s = shape("List", "", json!({"type": "object"}), None);
    assert_eq!(s.line(), "List(args?: {}): string");
}

#[test]
fn a_local_ref_resolves_a_remote_one_is_unknown_and_a_cycle_ends() {
    let params = json!({
        "type": "object",
        "$defs": {
            "Pt": {"type": "object", "properties": {"x": {"type": "number"}}, "required": ["x"]},
            "Node": {"type": "object", "properties": {"next": {"$ref": "#/$defs/Node"}}}
        },
        "properties": {
            "at": {"$ref": "#/$defs/Pt"},
            "far": {"$ref": "https://example.com/schema.json"},
            "gone": {"$ref": "#/$defs/Missing"}
        }
    });
    let line = sig(&shape("Go", "", params, None));
    assert_eq!(field(&line, "x"), "number");
    assert_eq!(field(&line, "far"), "unknown");
    assert_eq!(field(&line, "gone"), "unknown");
    let cyclic = json!({
        "$defs": {"Node": {"type": "object", "properties": {"next": {"$ref": "#/$defs/Node"}}}},
        "$ref": "#/$defs/Node"
    });
    // Met inside itself it ends, and not as a type nothing is known of.
    let walk = sig(&shape("Walk", "", json!({"type": "object"}), Some(cyclic)));
    assert!(!field(&walk, "next").is_empty(), "{walk}");
    assert_ne!(field(&walk, "next"), "unknown", "{walk}");
}

#[test]
fn a_declaration_has_the_whole_description_and_every_fields_constraints() {
    let params = json!({
        "type": "object",
        "properties": {
            "n": {"type": "integer", "description": "How many", "minimum": 1, "maximum": 50, "default": 10},
            "id": {"type": "string", "pattern": "^[a-z]+$"},
            "opts": {"type": "object", "properties": {"deep": {"type": "object", "properties": {"x": {"type": "string", "description": "the x"}}}}}
        },
        "required": ["id"]
    });
    let description = "First sentence. Second sentence.\n\nA whole paragraph more.";
    let d = shape("Pick", description, params, None).declaration();
    assert!(d.starts_with(description), "{d}");
    for part in [
        "Pick(args: {",
        "/** How many Default: 10. Min 1. Max 50. */",
        "n?: number;",
        "/** Pattern: /^[a-z]+$/. */",
        "id: string;",
        "/** the x */",
        "x?: string;",
        "}): string",
    ] {
        assert!(d.contains(part), "{part} not in:\n{d}");
    }
    assert!(!d.contains('…'), "a declaration elides nothing:\n{d}");
}

#[test]
fn a_summary_is_the_first_sentence_on_one_line_and_short() {
    assert_eq!(summary("Reads a file. Then more."), "Reads a file.");
    assert_eq!(
        summary("Lists files, e.g. src. More."),
        "Lists files, e.g. src."
    );
    assert_eq!(summary("  One line\nsecond line"), "One line");
    let long = "word ".repeat(60);
    let s = summary(&long);
    assert!(s.ends_with('…') && s.chars().count() <= 121, "{s}");
}

fn tool(name: &str) -> Shape {
    let params =
        json!({"type": "object", "properties": {"q": {"type": "string"}}, "required": ["q"]});
    shape(name, &format!("The {name} tool."), params, None)
}

fn shapes(names: &[&str]) -> Shapes {
    Shapes {
        list: names.iter().map(|n| tool(n)).collect(),
        others: Vec::new(),
        unlisted: Vec::new(),
    }
}

#[test]
fn describe_answers_a_name_or_a_list_and_refuses_one_not_callable() {
    let s = shapes(&["Read", "Grep"]);
    let declared = |name: &str| s.get(name).map(Shape::declaration).unwrap_or_default();
    let one = s.describe("\"Read\"").unwrap();
    assert_eq!(one, declared("Read"));
    let both = s.describe("[\"Read\",\"Grep\"]").unwrap();
    assert!(both.starts_with(&declared("Read")), "{both}");
    assert!(both.ends_with(&declared("Grep")), "{both}");
    assert!(both.len() > declared("Read").len() + declared("Grep").len());
    let refused = s.describe("\"Bash\"").unwrap_err();
    assert!(refused.contains("Bash"), "{refused}");
    assert!(s.describe("null").is_err());
}
