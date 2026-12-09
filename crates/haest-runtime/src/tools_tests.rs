use haest_core::ToolRef;
use haest_settings::Settings;

use super::*;

fn names(tools: &[ToolRef]) -> Vec<String> {
    tools.iter().map(|t| t.name().to_string()).collect()
}

/// The own tools `picked` names, with no jobs, no image and no WebSearch.
fn build(picked: &BuiltinTools) -> Tools {
    let skills = Skills::new(haest_core::MemFs::new());
    own_tools(
        picked,
        BuiltinOptions::new(),
        TaskBoard::default(),
        skills,
        None,
        None,
        false,
    )
}

#[tokio::test]
async fn explicit_end_turn_is_offered_to_main_and_subagents_independent_of_tools() {
    use haest_core::testing::{ScriptedProvider, text_answer};
    use haest_tools::{AgentDirectory, SpawnInput};
    use tokio_util::sync::CancellationToken;

    for (enabled, tools) in [(true, BuiltinTools::NONE), (false, BuiltinTools::ALL)] {
        let model = ScriptedProvider::new([text_answer("main"), text_answer("child")]);
        let settings = Settings {
            explicit_end_turn: enabled,
            tools,
            agents: true,
            ..crate::testkit::settings()
        };
        let inputs =
            crate::RuntimeInputs::new(settings, crate::World::files(haest_core::MemFs::new()))
                .with_models(model.resolver());
        let mut runtime = crate::build(
            inputs,
            crate::testkit::Recorded::default(),
            crate::testkit::Deny,
            crate::BuildOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(runtime.agent().explicit_end_turn(), enabled);
        let _ = runtime.run("hello", &mut Vec::new()).await;
        let _ = runtime
            .subagents()
            .spawn(
                &AgentRef::main(),
                SpawnInput::new("Check the tools.").with_description("Check tools"),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let requests = model.requests();
        for (agent, request) in ["main", "subagent"].into_iter().zip(&requests) {
            let offered = request.tools.iter().filter(|t| t.name == "EndTurn").count();
            assert_eq!(offered, usize::from(enabled), "{agent}");
        }
    }
}

/// The `[timeouts]` Bash settings reach the tool the model sees.
#[test]
fn bash_says_the_configured_timeouts() {
    let s = Settings {
        timeouts: haest_settings::TimeoutSettings {
            bash: std::time::Duration::from_secs(300),
            bash_max: std::time::Duration::from_secs(1_800),
            ..Default::default()
        },
        ..crate::testkit::settings()
    };
    let bash_only = BuiltinTools::from_words(["bash"]).unwrap();
    let skills = Skills::new(haest_core::MemFs::new());
    let base = crate::caps::builtin_options(&s, None);
    let tools = own_tools(
        &bash_only,
        base,
        TaskBoard::default(),
        skills,
        None,
        None,
        false,
    );
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    assert!(
        bash.description()
            .contains("Default timeout 300s, max 1800s"),
        "{}",
        bash.description()
    );
}

/// T81: with background jobs, `tool_guidance` changes what Bash says (how
/// to wait) and its tool guide line (V7), and nothing else about it.
#[test]
fn tool_guidance_reaches_bash_with_background_jobs() {
    let bash = |tool_guidance: bool| {
        let s = Settings {
            tool_guidance,
            ..crate::testkit::settings()
        };
        let jobs = haest_tools::JobHub::new(haest_tools::NoInbox);
        let base = crate::caps::builtin_options(&s, Some(jobs));
        let bash_only = BuiltinTools::from_words(["bash"]).unwrap();
        let skills = Skills::new(haest_core::MemFs::new());
        let tools = own_tools(
            &bash_only,
            base,
            TaskBoard::default(),
            skills,
            None,
            None,
            false,
        );
        let bash = tools.iter().find(|t| t.name() == "Bash").unwrap().clone();
        (bash.description(), bash.parameters(), bash.prompt_guide())
    };
    let (off, on) = (bash(false), bash(true));
    assert_ne!(off.0, on.0);
    assert_eq!(off.1, on.1);
    assert_ne!(off.2, on.2);
}

/// T81: `monitor` offers Monitor beside the job tools, and only with them.
#[test]
fn monitor_reaches_the_tools_with_background_jobs() {
    let names = |monitor: bool, jobs: bool| {
        let s = Settings {
            monitor,
            ..crate::testkit::settings()
        };
        let hub = jobs.then(|| haest_tools::JobHub::new(haest_tools::NoInbox));
        let base = crate::caps::builtin_options(&s, hub);
        let bash_only = BuiltinTools::from_words(["bash"]).unwrap();
        let skills = Skills::new(haest_core::MemFs::new());
        let tools = own_tools(
            &bash_only,
            base,
            TaskBoard::default(),
            skills,
            None,
            None,
            false,
        );
        tools
            .iter()
            .map(|t| t.name().to_string())
            .collect::<Vec<_>>()
    };
    assert!(names(true, true).contains(&"Monitor".to_string()));
    assert!(!names(false, true).contains(&"Monitor".to_string()));
    assert!(!names(true, false).contains(&"Monitor".to_string()));
}

/// T81 review V1: a built-in that runs the shell `command` it is given
/// (Bash, Monitor) is one the approval brake judges, so a new one cannot
/// slip past it.
#[test]
fn every_built_in_that_runs_a_command_is_judged_by_the_approval_brake() {
    let s = Settings {
        monitor: true,
        ..crate::testkit::settings()
    };
    let jobs = haest_tools::JobHub::new(haest_tools::NoInbox);
    let base = crate::caps::builtin_options(&s, Some(jobs));
    let skills = Skills::new(haest_core::MemFs::new());
    let tools = own_tools(
        &BuiltinTools::ALL,
        base,
        TaskBoard::default(),
        skills,
        None,
        None,
        false,
    );
    let runs_a_command = tools
        .iter()
        .filter(|t| t.parameters()["properties"]["command"].is_object());
    let names: Vec<String> = runs_a_command.map(|t| t.name().to_string()).collect();
    assert!(names.contains(&"Monitor".to_string()), "{names:?}");
    for name in names {
        assert!(haest_mods::SHELL_TOOLS.contains(&name.as_str()), "{name}");
    }
}

/// T81 review V23: every built-in's guide line is either haest 0.8.0's
/// (one of its six) or one `tool_guidance` holds back, so a new built-in's
/// line cannot reach the default prompt unnoticed.
#[test]
fn every_built_in_s_guide_line_is_old_or_held_back_by_tool_guidance() {
    const PLAIN: [&str; 6] = ["Read", "Write", "Edit", "Bash", "Grep", "Glob"];
    let s = Settings {
        monitor: true,
        ..crate::testkit::settings()
    };
    let jobs = haest_tools::JobHub::new(haest_tools::NoInbox);
    let base = crate::caps::builtin_options(&s, Some(jobs));
    let skills = Skills::new(haest_core::MemFs::new());
    let tools = own_tools(
        &BuiltinTools::ALL,
        base,
        TaskBoard::default(),
        skills,
        None,
        None,
        true,
    );
    for t in tools.iter().filter(|t| t.prompt_guide().is_some()) {
        let name = t.name();
        let held = crate::prompt::GUIDED_ONLY.contains(&name);
        assert!(PLAIN.contains(&name) != held, "{name}");
    }
}

#[test]
fn every_tools_word_picks_a_built_in_and_every_built_in_has_a_word() {
    for word in BuiltinTools::WORDS {
        let one = BuiltinTools::from_words([*word]).unwrap();
        assert!(!build(&one).is_empty(), "{word} picks nothing");
    }
    for tool in build(&BuiltinTools::ALL) {
        let builtin = haest_tools::BuiltinTool::of(tool.name());
        assert!(
            builtin.is_some_and(|b| BuiltinTools::WORDS.contains(&b.as_str())),
            "{}",
            tool.name()
        );
    }
}

#[test]
fn task_and_skill_tools_follow_their_switches() {
    assert!(build(&BuiltinTools::NONE).is_empty());
    let with = names(&build(&BuiltinTools {
        tasks: true,
        skill: true,
        ..BuiltinTools::NONE
    }));
    assert!(
        with.contains(&"Skill".to_string()) && with.len() > 1,
        "{with:?}"
    );
    assert!(!with.contains(&"Read".to_string()));
}
