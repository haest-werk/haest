//! A wrong call is told what is wrong and the signature that is right.

use haest_core::tool::JsonMap;
use serde_json::{Value, json};

use super::{shape, shapes, tool};
use crate::code::signature::Shapes;

fn grep() -> super::Shape {
    let params = json!({
        "type": "object",
        "properties": {
            "pattern": {"type": "string"},
            "head_limit": {"type": "number"},
            "multiline": {"type": "boolean"},
            "output_mode": {"type": "string", "enum": ["content", "files_with_matches", "count"]}
        },
        "required": ["pattern"]
    });
    shape("Grep", "Search files.", params, None)
}

pub(super) fn map(v: Value) -> JsonMap {
    v.as_object().cloned().unwrap_or_default()
}

#[test]
fn an_input_fits_or_says_which_field_is_wrong() {
    let g = grep();
    for fits in [
        json!({"pattern": "x"}),
        json!({"pattern": "x", "head_limit": "20", "multiline": "true", "output_mode": "count"}),
        json!({"pattern": "x", "output_mode": null, "head_limit": ""}),
    ] {
        assert_eq!(g.fit(&map(fits.clone())), Ok(()), "{fits}");
    }
    for (wrong, names) in [
        (json!({}), "pattern"),
        (json!({"pattern": null}), "pattern"),
        (
            json!({"pattern": "x", "glob_pattern": "*.rs"}),
            "glob_pattern",
        ),
        (
            json!({"pattern": "x", "output_mode": "lines"}),
            "output_mode",
        ),
        (json!({"pattern": 7}), "pattern"),
        (json!({"pattern": "x", "head_limit": "ten"}), "head_limit"),
        (json!({"pattern": "x", "multiline": "yes"}), "multiline"),
    ] {
        let why = g.fit(&map(wrong.clone())).expect_err(&wrong.to_string());
        assert!(why.contains(names), "{wrong}: {why}");
    }
    let open = shape(
        "Open",
        "",
        json!({"type": "object", "properties": {"a": {"type": "string"}}, "additionalProperties": true}),
        None,
    );
    assert_eq!(open.fit(&map(json!({"b": 1}))), Ok(()));
    let bare = shape("Bare", "", json!({"type": "object"}), None);
    assert_eq!(bare.fit(&map(json!({"anything": 1}))), Ok(()));
}

/// A required field that may be null (Pydantic's `str | None` with no
/// default, an OpenAI strict schema) is given when it is given as null: only
/// a key that is not there is missing.
#[test]
fn a_required_field_that_may_be_null_is_given_as_null() {
    let params = json!({
        "type": "object",
        "$defs": {"Cursor": {"type": ["string", "null"]}},
        "properties": {
            "q": {"type": "string"},
            "filter": {"anyOf": [{"type": "string"}, {"type": "null"}]},
            "cursor": {"$ref": "#/$defs/Cursor"},
            "mode": {"enum": ["a", null]},
            "any": {"description": "Anything at all"}
        },
        "required": ["q", "filter", "cursor", "mode", "any"]
    });
    let s = shape("mcp__s__search", "", params, None);
    let nulls = json!({"q": "x", "filter": null, "cursor": null, "mode": null, "any": null});
    assert_eq!(s.fit(&map(nulls)), Ok(()));
    // Left out, each is missing; and null is still no value for a field that takes none.
    let why = s.fit(&map(json!({"q": "x"}))).unwrap_err();
    for name in ["filter", "cursor", "mode", "any"] {
        assert!(why.contains(name), "{why}");
    }
    let why = s
        .fit(&map(
            json!({"q": null, "filter": "f", "cursor": "c", "mode": "a", "any": 1}),
        ))
        .unwrap_err();
    assert!(why.contains("`q`"), "{why}");
}

fn callable() -> Shapes {
    Shapes {
        list: vec![grep(), tool("Glob"), tool("mcp__gh__search_issues")],
        others: vec!["Bash".into()],
        unlisted: Vec::new(),
    }
}

#[test]
fn an_unknown_name_gets_the_nearest_signatures() {
    let s = callable();
    for (asked, want) in [
        ("grep", "Grep"),
        ("GREP", "Grep"),
        ("Gerp", "Grep"),
        ("search_issues", "mcp__gh__search_issues"),
        ("searchIssues", "mcp__gh__search_issues"),
    ] {
        let told = s.refuse(asked);
        let line = s.get(want).map(super::Shape::line).unwrap_or_default();
        assert!(told.contains(asked), "{told}");
        assert!(told.contains(&line), "{asked}: {told}");
    }
}

#[test]
fn a_name_near_nothing_gets_every_callable_name_and_one_outside_the_policy_is_told_so() {
    let s = callable();
    let far = s.refuse("Teleport");
    for name in s.names() {
        assert!(far.contains(name), "{far}");
    }
    assert!(!far.contains("(args"), "no signature is near: {far}");
    let outside = s.refuse("Bash");
    assert!(outside.contains("cannot be called from Code"), "{outside}");
    assert_ne!(
        outside,
        s.refuse("Bosh"),
        "a real tool and a typo read differently"
    );
}

#[test]
fn a_tool_called_as_a_global_is_told_how_to_call_it() {
    let s = callable();
    let told = s
        .not_defined("ReferenceError: Glob is not defined (line 2)", "Glob({})")
        .expect("Glob is callable");
    assert!(told.contains("tools.Glob("), "{told}");
    assert!(told.contains("(line 2)"), "{told}");
    let line = s.get("Glob").map(super::Shape::line).unwrap_or_default();
    assert!(told.contains(&line), "{told}");
    assert_eq!(
        s.not_defined("ReferenceError: foo is not defined (line 1)", "foo()"),
        None
    );
    assert_eq!(
        s.not_defined("TypeError: Glob is not a function", "tools.Glob.x()"),
        None
    );
}

/// A name that is no JavaScript identifier (an MCP server called
/// `brave-search`) cannot follow a dot: `tools.a-b()` is a subtraction. Its
/// line shows the call that works, and the `ReferenceError` the dotted call
/// ends in, which names only a part of it, is told so.
#[test]
fn a_name_that_is_no_identifier_is_listed_and_hinted_as_the_call_that_works() {
    let name = "mcp__brave-search__web_search";
    let call = format!("tools[\"{name}\"]");
    let s = Shapes {
        list: vec![tool(name), tool("Glob")],
        others: Vec::new(),
        unlisted: Vec::new(),
    };
    let hyphened = s.get(name).unwrap();
    assert!(hyphened.line().starts_with(&format!("{call}(args")));
    assert!(hyphened.declaration().contains(&format!("{call}(args")));
    assert!(s.get("Glob").unwrap().line().starts_with("Glob(args"));
    // `tools.mcp__brave-search__web_search(...)` reads as `tools.mcp__brave - search__web_search(...)`.
    let source = format!("return await tools.{name}({{}})");
    let told = s
        .not_defined(
            "ReferenceError: search__web_search is not defined (line 3)",
            &source,
        )
        .expect("a part of a callable name");
    assert!(told.contains(&call), "{told}");
    assert!(told.contains("(line 3)"), "{told}");
    assert_eq!(
        s.not_defined(
            "ReferenceError: web_search is not defined (line 3)",
            &source
        ),
        None,
        "not what follows a `-` in any callable name"
    );
}

/// Two tools whose names differ by a letter both leave the same
/// `ReferenceError` when called after a dot: the hint is for the one the
/// program wrote, not the first whose name holds the word.
#[test]
fn a_dotted_call_is_hinted_as_the_tool_the_program_wrote() {
    let (user, users) = ("mcp__notion__API-get-user", "mcp__notion__API-get-users");
    let s = shapes(&[user, users]);
    let error = "ReferenceError: get is not defined (line 1)";
    for (wrote, other) in [(user, users), (users, user)] {
        let told = s
            .not_defined(error, &format!("return await tools.{wrote}({{}})"))
            .expect("a callable tool, called after a dot");
        assert!(told.contains(&format!("tools[\"{wrote}\"](")), "{told}");
        assert!(!told.contains(&format!("\"{other}\"")), "{told}");
    }
    // A longer name that starts as a shorter one: the one written whole.
    let s = shapes(&["a-b", "a-b-c"]);
    let told = s
        .not_defined("ReferenceError: b is not defined", "await tools.a-b-c({})")
        .expect("a callable tool, called after a dot");
    assert!(told.contains("tools[\"a-b-c\"]("), "{told}");
}

/// A variable the program never defined is its own bug, also when a tool's
/// name holds the word: only a tool the program wrote after `tools.` is
/// hinted.
#[test]
fn an_undefined_variable_that_a_tools_name_holds_is_left_alone() {
    let s = shapes(&["mcp__db__get-data", "Glob"]);
    let error = "ReferenceError: data is not defined (line 1)";
    assert_eq!(s.not_defined(error, "return data.length"), None);
    assert_eq!(
        s.not_defined(error, "await tools.Glob({}); return data.length"),
        None
    );
    assert!(
        s.not_defined(error, "return await tools.mcp__db__get-data({})")
            .is_some()
    );
}
