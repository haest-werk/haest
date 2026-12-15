use super::*;
use crate::{JobHub, inbox};
use haest_core::ToolRef;

fn names(tools: &[ToolRef]) -> Vec<String> {
    tools.iter().map(|t| t.name().to_string()).collect()
}

#[test]
fn the_builtin_list_has_every_tool_with_its_kind_and_web_fetch_is_optional() {
    let all = builtin_tools(BuiltinOptions::default());
    assert_eq!(
        names(&all),
        ["Read", "Write", "Edit", "Bash", "Grep", "Glob", "WebFetch"]
    );
    let kinds: Vec<_> = all.iter().map(|t| t.kind()).collect();
    assert_eq!(
        kinds,
        [
            "file.read",
            "file.write",
            "file.edit",
            "shell.exec",
            "text.search",
            "file.glob",
            "web.fetch"
        ]
    );
    let read_only: Vec<_> = all
        .iter()
        .filter(|t| t.read_only())
        .map(|t| t.name())
        .collect();
    assert_eq!(read_only, ["Read", "Grep", "Glob", "WebFetch"]);
    let offline = builtin_tools(BuiltinOptions::new().without_web_fetch());
    assert!(!names(&offline).contains(&"WebFetch".to_string()));
}

/// `touches_workspace` and haest-runtime's Code policy go by FILE_TOOLS: a
/// renamed tool here would drop out of both silently.
#[test]
fn every_file_tool_is_a_builtin() {
    let all = names(&builtin_tools(BuiltinOptions::default()));
    for name in crate::FILE_TOOLS {
        assert!(all.iter().any(|t| t == name), "{name} is not a built-in");
    }
}

#[tokio::test]
async fn a_job_hub_adds_no_tools_after_bash() {
    // A job hub adds no tool of its own any more (T94 S5): Bash's
    // background switch is the only job surface, plus Monitor.
    let hub = JobHub::new(inbox::NoInbox);
    let opts = BuiltinOptions::new()
        .with_bash(BashOptions::default().with_jobs(hub))
        .without_web_fetch();
    let tools = builtin_tools(opts);
    assert_eq!(
        names(&tools),
        ["Read", "Write", "Edit", "Bash", "Grep", "Glob"]
    );
    let bash = &tools[3];
    assert!(bash.parameters()["properties"]["run_in_background"].is_object());
}

#[tokio::test]
async fn a_host_picks_built_ins_by_word_and_bash_brings_its_job_tools() {
    let pick = |words: &'static [BuiltinTool], jobs: Option<JobHub>| {
        let bash = jobs
            .into_iter()
            .fold(BashOptions::default(), BashOptions::with_jobs);
        let opts = BuiltinOptions::new().with_bash(bash);
        names(&builtin_tools_where(|t| words.contains(&t), opts).unwrap())
    };
    assert!(pick(&[], None).is_empty());
    let read_and_fetch = &[BuiltinTool::WebFetch, BuiltinTool::Read];
    assert_eq!(pick(read_and_fetch, None), ["Read", "WebFetch"]);
    let hub = JobHub::new(inbox::NoInbox);
    assert_eq!(pick(&[BuiltinTool::Bash], Some(hub)), ["Bash"]);
    let every = builtin_tools(BuiltinOptions::default());
    assert!(every.iter().all(|t| BuiltinTool::of(t.name()).is_some()));
}

/// T169: TaskStop comes with Bash's word, as Monitor does. A host that
/// gives one beside a job hub and no subagents offers it wherever Bash is
/// picked, so a job Bash starts can be stopped; without Bash it goes too.
#[tokio::test]
async fn task_stop_comes_with_bashs_word() {
    let hub = JobHub::new(inbox::NoInbox);
    let opts = || {
        let stop = crate::task_stop_tool(None::<crate::AgentDirectoryRef>, Some(hub.clone()));
        BuiltinOptions::new()
            .with_bash(BashOptions::default().with_jobs(hub.clone()))
            .with_task_stop(stop)
    };
    let pick = |word: BuiltinTool| names(&builtin_tools_where(|t| t == word, opts()).unwrap());
    assert_eq!(pick(BuiltinTool::Bash), ["Bash", "TaskStop"]);
    assert_eq!(pick(BuiltinTool::Read), ["Read"]);
}

/// T169: Bash's description points the model at Read, Grep and Glob only
/// where they are picked beside it, and drops the sentence with none of
/// them; with all three it reads as in 0.8.0. A model sent to a tool it
/// does not have calls it anyway or gives up.
#[test]
fn bash_names_only_the_file_tools_picked_beside_it() {
    use BuiltinTool::{Bash, Glob, Grep, Read};
    let bash = |words: &[BuiltinTool]| {
        let opts = BuiltinOptions::new().without_web_fetch();
        let tools = builtin_tools_where(|t| words.contains(&t), opts).unwrap();
        let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
        bash.description()
    };
    let names = |text: &str| {
        let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
        ["Read", "Grep", "Glob"]
            .into_iter()
            .filter(|t| words.contains(t))
            .collect::<Vec<_>>()
    };
    let all = bash(&[Bash, Read, Grep, Glob]);
    assert_eq!(
        all,
        builtin_tools(BuiltinOptions::new())
            .into_iter()
            .find(|t| t.name() == "Bash")
            .unwrap()
            .description()
    );
    assert_eq!(names(&all), ["Read", "Grep", "Glob"]);
    assert_eq!(names(&bash(&[Bash, Read])), ["Read"]);
    assert_eq!(names(&bash(&[Bash, Grep, Glob])), ["Grep", "Glob"]);
    assert!(names(&bash(&[Bash])).is_empty(), "{}", bash(&[Bash]));
}

#[test]
fn a_word_that_is_on_is_never_silently_dropped() {
    let skills = haest_core::skills::InlineSkills::default();
    let given = BuiltinOptions::new()
        .with_tasks(TaskBoard::default())
        .with_skill(SkillToolOptions::new(skills));
    let pick = |tool: BuiltinTool, opts: BuiltinOptions| builtin_tools_where(|t| t == tool, opts);
    let tasks = pick(BuiltinTool::Tasks, given.clone()).unwrap();
    assert_eq!(
        names(&tasks),
        ["TaskCreate", "TaskUpdate", "TaskList", "TaskGet"]
    );
    assert_eq!(names(&pick(BuiltinTool::Skill, given).unwrap()), ["Skill"]);
    for tool in [
        BuiltinTool::WebFetch,
        BuiltinTool::Tasks,
        BuiltinTool::Skill,
    ] {
        let none = BuiltinOptions::new().without_web_fetch();
        let err = pick(tool, none).err().unwrap();
        assert_eq!(err.tool, tool);
    }
}

#[test]
fn every_built_in_reads_and_parses_as_its_word() {
    for &tool in BuiltinTool::ALL {
        assert_eq!(tool.to_string().parse(), Ok(tool));
    }
    let err = "fetch".parse::<BuiltinTool>().unwrap_err();
    assert_eq!(err.word(), "fetch");
}

/// The kind and canonical input of every tool the model can call, as a host
/// reads them off the wire (`tool_call_shown`): a host draws each call from
/// these, so a changed kind or key is a wire change.
#[test]
fn every_tool_states_the_kind_and_canonical_input_a_host_draws_it_from() {
    use haest_core::JsonMap;
    use serde_json::json;

    let hub = JobHub::new(inbox::NoInbox);
    let opts = BuiltinOptions::new()
        .with_bash(BashOptions::default().with_jobs(hub.clone()))
        .with_tasks(haest_core::task_board::TaskBoard::default());
    let tools = builtin_tools(opts);
    let shown = |name: &str, input: serde_json::Value| -> (String, JsonMap) {
        let t = tools
            .iter()
            .find(|t| t.name() == name)
            .unwrap_or_else(|| panic!("{name}"));
        let input = input.as_object().unwrap().clone();
        (t.kind().to_string(), t.canonical_input(&input))
    };
    let canon = |v: serde_json::Value| v.as_object().unwrap().clone();

    assert_eq!(
        shown("TaskCreate", json!({"subject": "s"})),
        ("todo.create".into(), canon(json!({"subject": "s"})))
    );
    assert_eq!(shown("TaskUpdate", json!({"taskId": "1"})).0, "todo.update");
    assert_eq!(shown("TaskGet", json!({"taskId": "1"})).0, "todo.get");
    assert_eq!(shown("TaskList", json!({})).0, "todo.list");
    assert_eq!(
        shown("Grep", json!({"pattern": "x", "-i": true, "context": 3})).1,
        canon(json!({"pattern": "x", "caseInsensitive": true, "contextLines": 3}))
    );
}
