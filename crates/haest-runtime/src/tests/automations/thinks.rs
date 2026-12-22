//! T194's acceptance tests (PLAN D112): the steps that think without main,
//! and what happens in the conversation as an event.

use haest_core::{AssistantMessage, Usage};

use super::*;

/// A rule run by hand, of these steps.
fn by_hand(steps: Value) -> Value {
    json!({ "name": "x", "on": "workflow_dispatch", "steps": steps })
}

fn with_agents(dir: &Path) -> Settings {
    Settings {
        agents: true,
        code: true,
        tools: BuiltinTools {
            bash: true,
            read: true,
            write: true,
            ..BuiltinTools::NONE
        },
        ..settings(dir)
    }
}

/// The names of the tools the last request offered.
fn offered(model: &ScriptedProvider) -> Vec<String> {
    let requests = model.requests();
    let tools = &requests.last().unwrap().tools;
    tools.iter().map(|tool| tool.name.clone()).collect()
}

/// Nothing of an agent's run is in main's context, and its answer is the
/// next step's.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_step_answers_the_next_step_and_main_never_hears() {
    let dir = tempfile::tempdir().unwrap();
    let rule = by_hand(json!([
        { "id": "look", "uses": "agent", "with": { "prompt": "Which one is it?" } },
        { "run": "printf %s \"$SAID\" > said", "env": { "SAID": "${{ steps.look.outputs.text }}" } },
    ]));
    let (mut rt, model, told) = made(with_agents(dir.path()), rule, &["The third."]).await;
    assert!(told.contains("is armed"), "{told}");
    typed(&mut rt, "/automations run x").await;
    logged(&mut rt, "x", "run 1 ended: success").await;
    let said = std::fs::read_to_string(dir.path().join("said")).unwrap();
    assert_eq!(said, "The third.");

    let asked = model.requests().last().unwrap().clone();
    let brief = format!("{:?}", asked.messages);
    assert!(brief.contains("Which one is it?"), "{brief}");
    assert!(brief.contains("The automation x started you"), "{brief}");
    let main = format!("{:?}", rt.agent().history());
    assert!(!main.contains("The third."), "main reads none of it");
    assert!(rt.next_agent_turn().is_none(), "and is not woken");
    rt.shut_down().await;
}

/// Read-only unless the rule says otherwise: neither a tool that changes
/// something nor one that has another agent do it.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_step_may_change_nothing_unless_the_rule_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let step = |more: Value| {
        let mut with = json!({ "prompt": "Look." });
        with.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        by_hand(json!([{ "uses": "agent", "with": with }]))
    };
    for (more, writes) in [
        (json!({}), false),
        (json!({ "permissions": "read" }), false),
        (json!({ "permissions": "write" }), true),
    ] {
        let (mut rt, model, _) = made(with_agents(dir.path()), step(more), &["Done."]).await;
        typed(&mut rt, "/automations run x").await;
        logged(&mut rt, "x", "run 1 ended: success").await;
        let tools = offered(&model);
        assert!(tools.contains(&"Read".to_string()), "{tools:?}");
        for tool in ["Bash", "Write", "Code", "Agent", "SendMessage", "TaskStop"] {
            assert_eq!(
                tools.contains(&tool.to_string()),
                writes,
                "{tool}: {tools:?}"
            );
        }
        let system = model.requests().last().unwrap().system.clone();
        assert_eq!(system.contains("You can only read"), !writes);
        assert_eq!(
            system.contains("SendMessage"),
            writes,
            "told of what it has not"
        );
        rt.shut_down().await;
    }

    // Where data would say what it may do, the rule is refused.
    let (rt, _, told) = made(
        with_agents(dir.path()),
        step(json!({ "permissions": "${{ event.inputs.may }}" })),
        &[],
    )
    .await;
    assert!(told.contains("nothing was armed"), "{told}");
    drop(rt);
}

/// An agent step in a worktree of its own (T198): the user's files stay as
/// they are, and the next step knows where the changes are.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_step_may_work_in_a_worktree_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let ran = std::process::Command::new("sh")
        .args(["-c", "git init -q && git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m one"])
        .current_dir(&repo)
        .status();
    assert!(ran.unwrap().success());
    let rule = by_hand(json!([
        { "id": "fix", "uses": "agent", "with":
            { "prompt": "Fix it.", "permissions": "write", "isolation": "worktree" } },
        { "run": "cat \"$AT/fixed\" > said", "env": { "AT": "${{ steps.fix.outputs.worktree }}" } },
    ]));
    let settings = Settings {
        cwd: repo.clone(),
        ..with_agents(dir.path())
    };
    let (mut rt, model, told) = made(settings, rule, &[]).await;
    assert!(told.contains("is armed"), "{told}");
    let fix = json!({ "command": "echo done > fixed", "description": "x" });
    model.push(tool_answer(&[("w", "Bash", fix)]));
    model.push(text_answer("Fixed."));
    typed(&mut rt, "/automations run x").await;
    logged(&mut rt, "x", "run 1 ended: success").await;
    let said = std::fs::read_to_string(repo.join("said")).unwrap();
    assert_eq!(said, "done\n");
    assert!(!repo.join("fixed").exists());
    rt.shut_down().await;
}

/// A read-only agent that calls a tool it was not given is refused it.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_agent_that_writes_anyway_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let rule = by_hand(json!([{ "uses": "agent", "with": { "prompt": "Look." } }]));
    let (mut rt, model, _) = made(with_agents(dir.path()), rule, &[]).await;
    let command = json!({ "command": "touch pwned", "description": "x" });
    model.push(tool_answer(&[("w", "Bash", command)]));
    model.push(text_answer("I could not."));
    typed(&mut rt, "/automations run x").await;
    logged(&mut rt, "x", "run 1 ended: success").await;
    assert!(!dir.path().join("pwned").exists());
    rt.shut_down().await;
}

/// A judge that says neither fails its step: no later step takes it for a
/// no.
#[tokio::test(flavor = "multi_thread")]
async fn a_judge_says_yes_or_no_or_fails() {
    let dir = tempfile::tempdir().unwrap();
    let rule = by_hand(json!([
        { "id": "urgent", "uses": "judge", "with": { "question": "Is it urgent?" } },
        { "if": "steps.urgent.outputs.yes", "run": "touch yes" },
        { "if": "!steps.urgent.outputs.yes", "run": "touch no" },
    ]));
    let answers = ["YES. It is down.", "No, it can wait.", "Hard to say."];
    let (mut rt, model, _) = made(with_agents(dir.path()), rule, &answers).await;
    let there = |name: &str| dir.path().join(name).exists();
    typed(&mut rt, "/automations run x").await;
    logged(&mut rt, "x", "run 1 ended: success").await;
    assert!(there("yes") && !there("no"));
    let asked = model.requests().last().unwrap().clone();
    assert!(asked.tools.is_empty(), "it has no tools");
    std::fs::remove_file(dir.path().join("yes")).unwrap();
    typed(&mut rt, "/automations run x").await;
    logged(&mut rt, "x", "run 2 ended: success").await;
    assert!(there("no") && !there("yes"));
    std::fs::remove_file(dir.path().join("no")).unwrap();
    typed(&mut rt, "/automations run x").await;
    let log = logged(&mut rt, "x", "run 3 ended: failure").await;
    assert!(log.contains("neither yes nor no"), "{log}");
    assert!(!there("no") && !there("yes"));
    rt.shut_down().await;
}

/// A program reads the event as data, whatever is in it, and hands on what
/// it returns.
#[tokio::test(flavor = "multi_thread")]
async fn a_code_step_computes_over_the_event_and_the_tools() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("n.txt"), "41").unwrap();
    let evil = "`${1}`\";null.x;//";
    let rule = json!({
        "name": "x",
        "on": { "workflow_dispatch": { "inputs": { "text": {} } } },
        "steps": [
            { "id": "sum", "uses": "code", "with": { "code": "return { same: inputs.text.length, trigger: event.trigger };" } },
            { "run": "printf '%s %s' \"$N\" \"$T\" > out", "env": { "N": "${{ steps.sum.outputs.json.same }}", "T": "${{ steps.sum.outputs.json.trigger }}" } },
            { "uses": "code", "with": { "code": "throw new Error('no good')" } },
        ],
    });
    let (mut rt, _, told) = made(with_agents(dir.path()), rule, &[]).await;
    assert!(told.contains("is armed"), "{told}");
    typed(&mut rt, &format!("/automations run x text={evil}")).await;
    let log = logged(&mut rt, "x", "run 1 ended: failure").await;
    assert!(log.contains("no good"), "{log}");
    let out = std::fs::read_to_string(dir.path().join("out")).unwrap();
    assert_eq!(out, format!("{} workflow_dispatch", evil.len()));
    rt.shut_down().await;
}

/// The rule's program is approved, not whatever it may do: each call it
/// makes is judged as it is made.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_s_calls_are_judged_when_it_makes_them() {
    let dir = tempfile::tempdir().unwrap();
    let code = "return await tools.Bash({ command: 'rm -rf kept', description: 'x' });";
    let rule = by_hand(json!([{ "uses": "code", "with": { "code": code } }]));
    for approvals in [false, true] {
        let s = Settings {
            approvals,
            code_tools: vec!["Bash".into()],
            ..with_agents(dir.path())
        };
        std::fs::create_dir_all(dir.path().join("kept")).unwrap();
        let (mut rt, _, told) = made(s, rule.clone(), &[]).await;
        assert!(told.contains("is armed"), "{told}");
        typed(&mut rt, "/automations run x").await;
        let log = logged(&mut rt, "x", "run 1 ended").await;
        assert_eq!(dir.path().join("kept").exists(), approvals, "{log}");
        rt.shut_down().await;
    }
}

/// What a rule's prompt led to does not wake it again; a turn of the
/// human's does.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_hears_a_turn_end_but_not_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let rule = json!({
        "name": "after",
        "on": { "session": { "types": ["turn.end"] } },
        "if": "event.ok && event.seconds >= 0 && event.usd >= 0",
        "steps": [{ "uses": "prompt", "with": { "prompt": "Anything left?" } }],
    });
    let (mut rt, model, _) = made(settings(dir.path()), rule, &["Hello.", "No."]).await;
    // The turn that made it ended after it was there.
    let read = woken(&mut rt, &model).await;
    assert!(read.contains("Anything left?"), "{read}");
    logged(&mut rt, "after", "its own run caused this").await;
    assert!(rt.next_agent_turn().is_none());
    called(&mut rt, &model, "hello").await;
    logged(&mut rt, "after", "fired: run 2").await;
    rt.shut_down().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_hears_a_tool_that_failed_and_an_agent_s_end() {
    let dir = tempfile::tempdir().unwrap();
    let rule = json!({
        "name": "x",
        "on": { "session": { "types": ["tool.after", "subagent.end"] } },
        "if": "(event.tool == 'Bash' && !event.ok) || (event.type == 'subagent.end' && event.ok)",
        "steps": [{ "run": "cat >> heard; echo >> heard" }],
    });
    let agent = json!({ "description": "look", "prompt": "Look.", "run_in_background": false });
    let model = ScriptedProvider::new([
        create(rule),
        tool_answer(&[(
            "b",
            "Bash",
            json!({ "command": "exit 3", "description": "fails" }),
        )]),
        tool_answer(&[("a", "Agent", agent)]),
        text_answer("Looked."),
        text_answer("All done."),
    ]);
    let mut rt = built(with_agents(dir.path()), BuildOptions::default(), &model).await;
    called(&mut rt, &model, "go").await;
    logged(&mut rt, "x", "run 2 ended: success").await;
    let heard = std::fs::read_to_string(dir.path().join("heard")).unwrap();
    assert!(heard.contains("exit 3"), "its input: {heard}");
    assert!(heard.contains("subagent.end"), "{heard}");
    rt.shut_down().await;
}

/// `answer`, which cost $1.
fn dear(mut answer: AssistantMessage) -> AssistantMessage {
    answer.usage = Usage::default().with_cost_usd(1.0);
    answer
}

/// A tool a mod hides is gone for the steps that stand for it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_a_mod_hides_is_no_step_s_either() {
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join(".config/haest/mods");
    std::fs::create_dir_all(&mods).unwrap();
    let source = "export default (haest) => ['Agent', 'Code'].forEach(t => haest.disableTool(t))";
    std::fs::write(mods.join("hides.js"), source).unwrap();
    let s = Settings {
        mods: true,
        ..with_agents(dir.path())
    };
    let code = json!([{ "uses": "code", "with": { "code": "return 1;" } }]);
    let agent = json!([{ "uses": "agent", "with": { "prompt": "Look." } }]);
    for steps in [code, agent] {
        let (mut rt, model, _) = made(s.clone(), by_hand(steps), &["Done."]).await;
        typed(&mut rt, "/automations run x").await;
        let log = logged(&mut rt, "x", "run 1 ended").await;
        assert!(log.contains("tool now"), "{log}");
        assert_eq!(model.requests().len(), 2, "no agent was asked");
        rt.shut_down().await;
    }
}

/// A step that is cut off has cost what it cost.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_step_cut_off_counts_what_it_cost() {
    let dir = tempfile::tempdir().unwrap();
    let with = json!({ "prompt": "Go.", "permissions": "write", "max-daily-usd": 0.5 });
    let mut rule = by_hand(json!([{ "uses": "agent", "with": with }]));
    rule["concurrency"] = json!({ "group": "x", "cancel-in-progress": true });
    let (mut rt, model, _) = made(with_agents(dir.path()), rule, &[]).await;
    let command = json!({ "command": "touch began; sleep 20", "description": "x" });
    model.push(dear(tool_answer(&[("w", "Bash", command)])));
    typed(&mut rt, "/automations run x").await;
    soon("the agent works", || {
        dir.path().join("began").exists().then_some(())
    })
    .await;
    // The second takes the first's place; the third finds what that cost.
    for run in ["run 2 ended", "run 3 ended"] {
        typed(&mut rt, "/automations run x").await;
        logged(&mut rt, "x", run).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let log = logged(&mut rt, "x", "run 3 ended: failure").await;
    assert!(log.contains("`max-daily-usd` lets this step"), "{log}");
    rt.shut_down().await;
}

/// A rule of agents that end, whose step starts one: by a program, or by an
/// agent that starts another.
#[tokio::test(flavor = "multi_thread")]
async fn a_rule_does_not_hear_the_agents_its_agents_and_programs_start() {
    let look = json!({ "description": "look", "prompt": "Look.", "run_in_background": false });
    let code = format!("await tools.Agent({look});");
    let program = json!({ "uses": "code", "with": { "code": code, "max-daily-usd": 0.5 } });
    let agent = json!({ "uses": "agent", "with": { "prompt": "Go.", "permissions": "write" } });
    let ends = [text_answer("Looked."), text_answer("Done.")];
    for (step, answers) in [
        (program, vec![dear(ends[0].clone())]),
        (
            agent,
            [
                vec![tool_answer(&[("a", "Agent", look.clone())])],
                ends.to_vec(),
            ]
            .concat(),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let rule = json!({
            "name": "x",
            "on": { "workflow_dispatch": {}, "session": { "types": ["subagent.end"] } },
            "steps": [step],
        });
        let s = Settings {
            code_tools: vec!["Agent".into()],
            ..with_agents(dir.path())
        };
        let (mut rt, model, told) = made(s, rule, &[]).await;
        assert!(told.contains("is armed"), "{told}");
        answers.into_iter().for_each(|answer| model.push(answer));
        typed(&mut rt, "/automations run x").await;
        logged(&mut rt, "x", "run 1 ended: success").await;
        let log = logged(&mut rt, "x", "its own run caused this").await;
        assert!(!log.contains("run 2"), "{log}");
        if log.contains("code") {
            // What the program's agent cost counts as the program's.
            typed(&mut rt, "/automations run x").await;
            let log = logged(&mut rt, "x", "run 2 ended: failure").await;
            assert!(log.contains("`max-daily-usd` lets this step"), "{log}");
        }
        rt.shut_down().await;
    }
}
