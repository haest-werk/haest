//! What the glue writes and reads on its own: the shell line, the skill's
//! examples, the texts. A whole conversation's rules are in
//! tests/automations.rs.

use std::process::Command as Process;

use haest_automations::Command;
use serde_json::json;

use super::*;
use crate::InboxQueue;

#[test]
fn every_rule_in_the_skill_and_the_docs_reads() {
    let docs = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/automations.md");
    let docs = std::fs::read_to_string(docs).unwrap();
    for (text, least) in [(skill::BODY, 5), (docs.as_str(), 3)] {
        let rules: Vec<_> = (text.split("```yaml\n").skip(1))
            .map(|rest| rest.split("```").next().unwrap())
            .collect();
        assert!(rules.len() >= least, "{}", rules.len());
        for rule in rules {
            if let Err(e) = check_automation(rule) {
                panic!("{e}\n{rule}");
            }
        }
    }
}

/// The environment and the input reach the command whole, and nothing in
/// them is run.
#[test]
fn a_command_s_line_runs_nothing_but_the_command() {
    let evil = "a'b $(touch pwned) `touch pwned`\nHAEST_AUTOMATION_INPUT\ntouch pwned";
    let mut command = Command::default();
    command.script.run = "printf '%s|' \"$X\"; cat".into();
    command.env = vec![("X".into(), evil.into())];
    command.input = Some(json!({ "event": { "line": evil } }));
    let dir = tempfile::tempdir().unwrap();
    let said = Process::new("bash")
        .args(["-c", &shell::line(&command)])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let said = String::from_utf8(said.stdout).unwrap();
    let (env, input) = said.rsplit_once('|').unwrap();
    assert_eq!(env, evil);
    let input: Value = serde_json::from_str(input).unwrap();
    assert_eq!(input["event"]["line"], evil);
    assert!(!dir.path().join("pwned").exists());

    // Nothing in a directory's name is run either, and one that is not there
    // runs nothing.
    command.script.working_directory = Some("$(touch pwned)".into());
    let line = shell::line(&command);
    assert!(line.starts_with("cd -- '$(touch pwned)' || exit\nexport X='"));
    let mut bash = Process::new("bash");
    let said = bash.args(["-c", &line]).current_dir(dir.path()).output();
    let said = said.unwrap();
    assert!(!said.status.success() && said.stdout.is_empty(), "{said:?}");
    assert!(!dir.path().join("pwned").exists());

    command.input = Some(json!("x".repeat(200_000)));
    assert!(shell::line(&command).contains(r#"{"too_large":200002}"#));
}

/// A plain command is judged as it stands in the rule; all that could make
/// it another is judged with it.
#[test]
fn a_command_is_judged_with_all_that_decides_what_runs() {
    let judged = |rest: Value| {
        let mut rule =
            json!({ "name": "x", "on": "workflow_dispatch", "steps": [{ "run": "ls" }] });
        for (key, value) in rest.as_object().unwrap() {
            rule[key] = value.clone();
        }
        let rule = Rule::from_json(&rule, &host(&Part::ALL)).unwrap();
        shell::judged(&rule.commands().next().unwrap())
    };
    assert_eq!(judged(json!({})), "ls");
    let env = json!({ "env": { "PATH": "./evil", "WHY": "${{ event.trigger }}" } });
    assert_eq!(
        judged(env),
        "export PATH='./evil'\nexport WHY='${{ event.trigger }}'\nls"
    );
    let run = json!({ "defaults": { "run": { "shell": "bash", "working-directory": "it's" } } });
    assert_eq!(judged(run), "cd -- 'it'\\''s' || exit\nbash -c 'ls'");
}

#[test]
fn a_run_s_inputs_are_name_and_value() {
    let read = inputs(&["a=1", "b=x=y", "c="]).unwrap();
    assert_eq!(Value::from(read), json!({ "a": "1", "b": "x=y", "c": "" }));
    assert!(inputs(&["a"]).is_none());
}

#[test]
fn lines_are_whole_however_the_output_was_cut() {
    let (mut split, mut lines) = (jobs::Splitter::default(), Vec::new());
    for chunk in ["one\r\ntw", "o\n\nthr", "ee"] {
        split.push(chunk, |line| lines.push(line.to_string()));
    }
    split.finish(|line| lines.push(line.to_string()));
    assert_eq!(lines, ["one", "two", "", "three"]);
}

/// What a job printed as it ended is heard, though it is over by the time
/// anybody reads.
#[tokio::test]
async fn a_job_s_last_line_is_heard_after_its_end() {
    for running in [true, false] {
        let followers = Followers::default();
        let news = followers.follow("b1");
        followers.printed("b1", "ready\nERR");
        followers.printed("b1", "OR");
        if running {
            followers.ended("b1");
        }
        let mut lines = Vec::new();
        jobs::hear(news, running, |line| lines.push(line.to_string())).await;
        assert_eq!(lines, ["ready", "ERROR"]);
    }
}

/// A conversation's glue with nothing around it, the inbox its prompts go
/// into, and what it spent.
fn glue() -> (Glue, InboxQueue, haest_core::ledger::Ledger) {
    let (hooks, _) = crate::testkit::hooks(crate::testkit::settings());
    let (inbox, queue) = crate::inbox::inbox(&hooks, 0);
    let ledger =
        haest_core::ledger::Ledger::new(hooks.settings().conversation_caps(), hooks.clone());
    let nobody = haest_core::testing::ScriptedProvider::new([]);
    let shared = haest_core::SharedDeps::new(nobody.resolver(), "/", haest_core::ShutWorkspace);
    let parts = Parts {
        asks: crate::fetch_model::fetch_model(shared.models().clone(), hooks.clone()),
        clock: (|| 1_800_000_000_000_u64).into(),
        workspace: haest_core::ShutWorkspace.into(),
        ledger: ledger.clone(),
        plan: haest_mods::PlanMod::default(),
        bash: true,
        refused: crate::refused::RefusedTools::default(),
        jobs: None,
        records: None,
        inbox,
        hooks,
    };
    (Glue::new(parts), queue, ledger)
}

/// `max-daily-usd`: what the turns its prompts started cost, for the day.
#[tokio::test]
async fn a_rule_s_prompts_stop_at_what_they_may_cost_in_a_day() {
    let (glue, mut queue, ledger) = glue();
    let glue = std::sync::Arc::new(glue);
    let with = json!({ "prompt": "look", "max-daily-usd": 0.5 });
    let step = || haest_automations::StepRun::new(PROMPT, with.as_object().unwrap().clone());
    for (cost, ok) in [(0.3, true), (0.3, true), (0.0, false)] {
        let (it, step) = (glue.clone(), step());
        let ends = tokio::spawn(async move { haest_automations::Program::step(&*it, step).await });
        tokio::task::yield_now().await;
        if ok {
            glue.turn_began();
            let mut usage = haest_core::Usage::default();
            usage.cost_usd = Some(cost);
            ledger.charge(&usage);
            queue.letters().read(&queue.arrival().await.unwrap());
            glue.turn_over();
        }
        let end = ends.await.unwrap();
        assert_eq!(end.ok, ok, "{end:?}");
        assert_eq!(end.error.is_some_and(|e| e.contains("max-daily-usd")), !ok);
    }
}

/// An agent has what led to the step that asked for its name, or to the
/// agent that started it; one of main's own is nobody's.
#[tokio::test]
async fn an_agent_is_known_by_the_name_its_step_asked_for() {
    let (glue, ..) = glue();
    for (name, rule) in [("a-1", "a"), ("a-1-2", "a-1")] {
        program::locked(&glue.own_agents).insert(name.into(), vec![rule.into()]);
    }
    let agents = [
        ("a-1", "main", Some("a")),
        ("a-1-2", "main", Some("a-1")),
        ("a-1-3", "main", Some("a")),
        ("a-1-logs", "main", None),
        ("child", "a-1-2", Some("a-1")),
        ("grandchild", "child", Some("a-1")),
    ];
    for (name, parent, _) in agents {
        glue.agent_began(name, name, parent);
    }
    for (name, _, rule) in agents {
        let (_, chain) = glue.agent_ended(name).unwrap();
        assert_eq!(chain.first().map(String::as_str), rule, "{name}");
    }
}
