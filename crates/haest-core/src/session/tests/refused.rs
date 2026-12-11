//! The tools the human refused for the session: the last record wins, a
//! record of none clears them, and a file with no such record has none.

use super::*;

fn refused(t: u64, tools: &[&str]) -> String {
    let record = SessionRecord::RefusedTools {
        t,
        tools: tools.iter().map(ToString::to_string).collect(),
    };
    serde_json::to_string(&record).unwrap()
}

#[test]
fn the_last_refused_tools_record_wins() {
    let file = [refused(1, &["Bash"]), refused(2, &["Bash", "Write"])].join("\n");
    let s = replay(&file);
    assert_eq!(s.refused_tools, Some(vec!["Bash".into(), "Write".into()]));
    assert_eq!(s.corrupt_lines, 0);

    let cleared = [refused(1, &["Bash"]), refused(2, &[])].join("\n");
    assert_eq!(replay(&cleared).refused_tools, Some(Vec::new()));
}

/// The line as the file keeps it (D3): a later haest reads this one, and
/// writes this shape.
#[test]
fn the_refused_tools_line_keeps_its_shape() {
    let line = r#"{"type":"refused_tools","t":1,"tools":["Bash"]}"#;
    assert_eq!(replay(line).refused_tools, Some(vec!["Bash".into()]));
    assert_eq!(replay(line).corrupt_lines, 0);
    let written = serde_json::to_value(SessionRecord::RefusedTools {
        t: 1,
        tools: vec!["Bash".into()],
    })
    .unwrap();
    assert_eq!(
        written,
        serde_json::from_str::<serde_json::Value>(line).unwrap()
    );
}

#[test]
fn a_file_without_the_record_refuses_nothing() {
    let file = r#"{"type":"message","t":1,"message":{"role":"user","content":"hi"}}"#;
    assert_eq!(replay(file).refused_tools, None);
}
