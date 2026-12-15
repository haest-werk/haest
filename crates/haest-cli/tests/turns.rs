//! Turns as the `haest` binary runs them, against a model on a local socket:
//! the session runs the turn, and the terminal shows its stream.

mod support;

use serde_json::Value;
use support::{FakeModel, Home, LOCAL_KEY, Reply, stderr, teaches_anvil};

#[test]
fn print_mode_prints_the_answer_and_the_cost_line_after_it() {
    let home = Home::new("print-turn");
    let model = FakeModel::new([Reply::Text("hello there".into())]);
    home.serve(&model);

    let out = home.haest(&["-p", "say hello", "-m", "local:m"], &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "hello there\n");
    assert!(stderr(&out).contains("10 in / 2 out"), "{}", stderr(&out));
    let sent = model.requests();
    assert_eq!(sent.len(), 1);
    let last = &sent[0]["messages"].as_array().unwrap().last().unwrap()["content"];
    assert!(last.to_string().contains("say hello"), "{last}");
    assert_eq!(home.sessions().len(), 1, "the session was saved");
}

#[test]
fn json_mode_is_one_numbered_stream_of_the_whole_run() {
    let home = Home::new("json-turn");
    let model = FakeModel::new([Reply::Text("hi".into())]);
    home.serve(&model);

    let out = home.haest(&["--json", "-p", "say hi", "-m", "local:m"], &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let lines: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let sid = lines[0]["sid"].as_str().unwrap();
    for (n, line) in lines.iter().enumerate() {
        assert_eq!(line["v"], 1, "{line}");
        assert_eq!(line["sid"], sid, "{line}");
        assert_eq!(
            line["seq"],
            n as u64 + 1,
            "one stream, numbered from 1: {line}"
        );
    }
    let types: Vec<&str> = lines.iter().map(|l| l["type"].as_str().unwrap()).collect();
    let at = |t: &str| {
        types
            .iter()
            .position(|x| *x == t)
            .unwrap_or_else(|| panic!("no {t}: {types:?}"))
    };
    assert!(
        at("user") < at("text_delta") && at("text_delta") < at("turn_end"),
        "{types:?}"
    );
    let states: Vec<&str> = (lines.iter())
        .filter(|l| l["type"] == "status")
        .map(|l| l["state"].as_str().unwrap())
        .collect();
    assert_eq!(states.first(), Some(&"idle"));
    assert!(states.contains(&"running"), "{states:?}");
    assert_eq!(states.last(), Some(&"idle"), "{states:?}");
    assert!(stderr(&out).is_empty(), "{}", stderr(&out));
}

/// The tools a `--profile freehand -p` run sends the model, as `home`
/// runs it: each one's `function` object (name, description, parameters).
fn freehand_tools(home: &Home) -> Vec<Value> {
    let model = FakeModel::new([Reply::Text("done".into())]);
    home.serve(&model);
    let args = ["--profile", "freehand", "-p", "hi", "-m", "local:m"];
    let out = home.haest(&args, &[LOCAL_KEY]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let sent = model.requests();
    let tools = sent[0]["tools"].as_array().cloned().unwrap_or_default();
    tools.into_iter().map(|t| t["function"].clone()).collect()
}

/// T169: the `freehand` profile hands the model Bash and TaskStop: Bash
/// starts background jobs on the real disk, and TaskStop stops them with
/// subagents off. Before, it got Bash alone, and a job it started could
/// never be stopped.
#[test]
fn freehand_hands_the_model_bash_and_task_stop() {
    let tools = freehand_tools(&Home::new("freehand-tools"));
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, ["Bash", "TaskStop"], "{tools:?}");
}

/// T169: freehand's Bash points the model at no tool it lacks. Before, its
/// description said "Prefer Read/Grep/Glob" with none of them offered, and
/// a model sent to a tool it does not have calls it anyway or gives up.
#[test]
fn freehand_s_bash_names_no_tool_it_lacks() {
    // haest's other tools, every one of which freehand turns off.
    const OTHERS: [&str; 18] = [
        "Read",
        "Write",
        "Edit",
        "Grep",
        "Glob",
        "WebFetch",
        "WebSearch",
        "Monitor",
        "Agent",
        "SendMessage",
        "Code",
        "Skill",
        "ToolSearch",
        "TaskCreate",
        "TaskUpdate",
        "TaskList",
        "TaskGet",
        "GenerateImage",
    ];
    let tools = freehand_tools(&Home::new("freehand-bash"));
    let bash = tools.iter().find(|t| t["name"] == "Bash").expect("Bash");
    let said = format!("{} {}", bash["description"], bash["parameters"]);
    let words: Vec<&str> = said.split(|c: char| !c.is_alphanumeric()).collect();
    for other in OTHERS {
        assert!(!words.contains(&other), "Bash names {other}: {said}");
    }
}

/// A print run ends with its answer, so nobody can answer an ANVIL block in
/// it: `-p`, and a prompt read from a stdin that is not a terminal, teach
/// the model none whatever `anvil` says. `--json` hands the frames to a
/// program, which the setting says answers them.
#[test]
fn a_print_run_teaches_no_anvil_block_and_json_what_the_setting_says() {
    for (name, args, taught) in [
        ("teach-p", &["-p", "deploy"][..], false),
        ("teach-stdin", &[][..], false),
        ("teach-json", &["--json", "-p", "deploy"], true),
    ] {
        let home = Home::new(name);
        let model = FakeModel::new([Reply::Text("ok".into())]);
        home.serve(&model);
        let prompt = home.0.join("prompt.txt");
        std::fs::write(&prompt, "deploy").unwrap();
        let mut cmd = home.command(&[&["-m", "local:m", "--anvil", "choice"], args].concat());
        let stdin = std::fs::File::open(&prompt).unwrap();
        let out = cmd
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(stdin)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{name}: {}", stderr(&out));
        let sent = model.requests();
        assert_eq!(sent.len(), 1, "{name}");
        assert_eq!(teaches_anvil(&sent[0]), taught, "{name}");
    }
}
