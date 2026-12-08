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
