use super::*;

/// The value of `k` in a map that goes on after it, as a rule file has it.
fn value(raw: &str) -> Result<Value, YamlError> {
    match read(&format!("k: {raw}\nz: end\n"))?.value {
        Value::Map(mut m) if m.len() == 2 && m[1].value.value == Value::Text("end".into()) => {
            Ok(m.swap_remove(0).value.value)
        }
        other => panic!("{raw:?} took its neighbor in: {other:?}"),
    }
}

fn quoted(s: &str) -> Result<Value, YamlError> {
    Ok(Value::Quoted(s.into()))
}

/// What YAML 1.1 and 1.2 loaders turn into a bool, a number, a date or null.
#[test]
fn no_type_is_guessed() {
    for raw in [
        "no",
        "on",
        "1.10",
        "015",
        "12:30",
        "~",
        "null",
        "0x1F",
        "1e3",
        "2026-12-22",
    ] {
        assert_eq!(value(raw), Ok(Value::Text(raw.into())));
    }
}

#[test]
fn a_value_yaml_would_lose_is_refused() {
    let quotes = |first| Err(YamlError::NeedsQuotes { line: 1, first });
    assert_eq!(value("!steps.test.ok"), quotes('!'));
    assert_eq!(value("&x hello"), quotes('&'));
    for raw in ["*x", "*/5 * * * *", "**/*.rs", "a ? b : c", "a: b"] {
        assert!(value(raw).is_err(), "{raw}");
    }
    assert_eq!(
        value("Fix issue #12 today"),
        Ok(Value::Cut("Fix issue".into()))
    );
    assert_eq!(value("#12"), Ok(Value::Empty));
}

#[test]
fn quotes_make_any_of_them_plain_text() {
    assert_eq!(value("'!steps.test.ok'"), quoted("!steps.test.ok"));
    assert_eq!(value("\"*/5 * * * *\""), quoted("*/5 * * * *"));
    assert_eq!(value("\"a #b\""), quoted("a #b"));
    assert_eq!(value("''"), quoted(""), "quoted, nothing is a value");
}

#[test]
fn a_comment_in_its_usual_places_is_a_comment() {
    let file = "# top\nsteps:\n  - id: t   # a note\n    run: |\n      echo hi # kept\n      # kept too\n    # at the key\n    if: a == b\n# end\n";
    let Value::Map(top) = read(file).unwrap().value else {
        panic!("a map")
    };
    let Value::List(steps) = &top[0].value.value else {
        panic!("a list")
    };
    let Value::Map(step) = &steps[0].value else {
        panic!("a map")
    };
    let got: Vec<_> = (step.iter())
        .map(|e| (e.line, e.key.as_str(), e.value.value.clone()))
        .collect();
    assert_eq!(
        got,
        [
            (3, "id", Value::Cut("t".into())),
            (
                4,
                "run",
                Value::Quoted("echo hi # kept\n# kept too\n".into())
            ),
            (8, "if", Value::Text("a == b".into())),
        ]
    );
}

#[test]
fn a_comment_line_that_falls_out_of_its_block_is_refused() {
    let file = "run: |\n    echo one\n  # two\nz: end\n";
    assert_eq!(read(file), Err(YamlError::LostLine { line: 1 }));
}

#[test]
fn a_file_of_another_shape_is_refused() {
    assert_eq!(read("# only a comment\n"), Err(YamlError::Nothing));
    assert!(matches!(
        read("a: 1\nb: 2\na: 3\n"),
        Err(YamlError::RepeatedKey { line: 3, .. })
    ));
    assert!(matches!(
        read("a: 1\n---\nb: 2\n"),
        Err(YamlError::SecondDocument { .. })
    ));
    assert!(matches!(
        read("[a]: 1\n"),
        Err(YamlError::KeyNotText { line: 1 })
    ));
    assert_eq!(read(&" ".repeat(MAX_BYTES + 1)), Err(YamlError::TooLong));
    let deep = format!("{}a", "- ".repeat(MAX_DEPTH + 1));
    assert_eq!(read(&deep), Err(YamlError::TooDeep { line: 1 }));
    // Far deeper than a recursive reader's stack takes.
    assert!(read(&"[".repeat(100_000)).is_err());
    assert!(read(&"- ".repeat(100_000)).is_err());
}

/// Pieces YAML gives a meaning of its own, and some it does not.
const PIECES: [&str; 44] = [
    "a",
    "ok",
    "steps.t.ok",
    " ",
    "  ",
    "!",
    "#",
    " #",
    "*",
    "&",
    "&x ",
    "'",
    "\"",
    ":",
    ": ",
    "?",
    "? ",
    "|",
    ">",
    "-",
    "- ",
    "%",
    "@",
    "`",
    "{",
    "}",
    "[",
    "]",
    ",",
    "\\",
    "\\n",
    "==",
    "&&",
    "||",
    "1.10",
    "~",
    "null",
    "\t",
    "---",
    "...",
    "é",
    "$",
    "(",
    "<<",
];

/// The same numbers every run (xorshift), so a failure repeats.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn line(&mut self, most: usize) -> String {
        (0..self.below(most + 1))
            .map(|_| PIECES[self.below(PIECES.len())])
            .collect()
    }
}

const TRIES: usize = 60_000;

/// The one promise of this file: a value comes back exact, is refused, or
/// says what it is (cut, empty, a list, a map, a quoted string).
#[test]
fn no_unquoted_value_is_ever_changed_in_silence() {
    let (mut random, mut exact) = (Random(0x9E37_79B9_7F4A_7C15), 0);
    for _ in 0..TRIES {
        let raw = random.line(8);
        let meant = raw.trim_matches([' ', '\t']);
        let Ok(node) = read(&format!("k: {raw}\nz: end\n")) else {
            continue;
        };
        let Value::Map(m) = node.value else { continue };
        if let Value::Text(got) = &m[0].value.value {
            assert_eq!(got, meant, "{raw:?}");
            exact += 1;
        }
    }
    assert!(exact > TRIES / 10, "the test hardly tested: {exact}");
}

#[test]
fn no_block_is_ever_changed_in_silence() {
    let (mut random, mut exact) = (Random(0x2545_F491_4F6C_DD1D), 0);
    let indent = |l: &str| l.len() - l.trim_start_matches(' ').len();
    for _ in 0..TRIES {
        let lines: Vec<String> = (0..=random.below(4)).map(|_| random.line(6)).collect();
        // YAML takes the first written line's indent for the block's margin.
        let first = lines.iter().find(|l| !l.trim_matches(' ').is_empty());
        let margin = first.map_or(0, |l| indent(l));
        let meant: Vec<&str> = lines.iter().map(|l| &l[margin.min(indent(l))..]).collect();
        let block: String = lines.iter().map(|l| format!("  {l}\n")).collect();
        let Ok(node) = read(&format!("k: |\n{block}z: end\n")) else {
            continue;
        };
        let Value::Map(m) = node.value else { continue };
        if let Value::Quoted(got) = &m[0].value.value {
            // Blanks alone on the last lines may go: nobody can see them.
            assert_eq!(got.trim_end(), meant.join("\n").trim_end(), "{block:?}");
            exact += 1;
        }
    }
    assert!(exact > TRIES / 4, "the test hardly tested: {exact}");
}

/// Data as a step's `with` reads it.
fn json(node: &Node) -> serde_json::Value {
    match &node.value {
        Value::Empty => panic!("data has no empty value"),
        Value::Cut(text) => panic!("cut at a comment: {text:?}"),
        Value::Text(text) => plain_json(text),
        Value::Quoted(text) => text.as_str().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(entries) => (entries.iter())
            .map(|e| (e.key.clone(), json(&e.value)))
            .collect(),
    }
}

impl Random {
    fn json(&mut self, depth: usize) -> serde_json::Value {
        let lines = |random: &mut Self| -> String {
            let lines: Vec<String> = (0..=random.below(3)).map(|_| random.line(4)).collect();
            lines.join(["\n", "\n\n", "\r\n", "\u{2028}"][random.below(4)])
        };
        let few = self.below(4);
        match self.below(if depth == 0 { 4 } else { 7 }) {
            0 => {
                let plain = ["null", "true", "false", "0", "-7", "1.5", "1e+300"];
                serde_json::from_str(plain[self.below(plain.len())]).unwrap()
            }
            1 => self.line(5).into(),
            2 | 3 => lines(self).into(),
            4 => (0..few).map(|_| self.json(depth - 1)).collect(),
            _ => (0..few)
                .map(|_| (self.line(3), self.json(depth - 1)))
                .collect(),
        }
    }
}

/// What a tool hands over as JSON is written as a file that says the same,
/// and that file written again is the same file.
#[test]
fn data_written_as_yaml_reads_back_as_it_was() {
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    for _ in 0..20_000 {
        let given = serde_json::json!({ "with": [random.json(4)] });
        let written = Node::from_json(&given).unwrap().write();
        let read = read(&written).unwrap_or_else(|e| panic!("{e}: {given}\n{written}"));
        assert_eq!(json(&read), given, "{written}");
        assert_eq!(read.write(), written);
    }
}

#[test]
fn json_leaves_out_what_is_null_but_not_in_data() {
    let given = serde_json::json!({
        "name": "a", "if": null, "steps": [{ "wait-all": null }, { "with": { "x": null } }],
    });
    let written = Node::from_json(&given).unwrap().write();
    assert_eq!(
        written,
        "name: a\nsteps:\n  - wait-all: null\n  - with:\n      x: null\n"
    );
    let long = serde_json::json!({ "x".repeat(2000): 1 });
    assert!(Node::from_json(&long).unwrap_err().contains("100"));
}

/// The parser's own positions are off after such a block.
#[test]
fn a_block_with_an_accent_in_it_shifts_nothing_after_it() {
    for end in ["\n", "\r\n", "\r"] {
        let file = ["a: |", "  é é", "b: -7", "c: Fix #7", "d: x"].join(end);
        let Value::Map(got) = read(&file).unwrap().value else {
            panic!("a map")
        };
        let got: Vec<_> = got.into_iter().map(|e| (e.line, e.value.value)).collect();
        assert_eq!(
            got[1..],
            [
                (3, Value::Text("-7".into())),
                (4, Value::Cut("Fix".into())),
                (5, Value::Text("x".into())),
            ],
            "{end:?}"
        );
    }
}
