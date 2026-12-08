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
    )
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
    let tools = own_tools(&bash_only, base, TaskBoard::default(), skills, None, None);
    let bash = tools.iter().find(|t| t.name() == "Bash").unwrap();
    assert!(
        bash.description()
            .contains("Default timeout 300s, max 1800s"),
        "{}",
        bash.description()
    );
}

/// T81: with background jobs, `tool_guidance` changes what Bash says (how
/// to wait), and nothing else about it.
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
        let tools = own_tools(&bash_only, base, TaskBoard::default(), skills, None, None);
        let bash = tools.iter().find(|t| t.name() == "Bash").unwrap().clone();
        (bash.description(), bash.parameters())
    };
    let (off, on) = (bash(false), bash(true));
    assert_ne!(off.0, on.0);
    assert_eq!(off.1, on.1);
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
        let tools = own_tools(&bash_only, base, TaskBoard::default(), skills, None, None);
        tools
            .iter()
            .map(|t| t.name().to_string())
            .collect::<Vec<_>>()
    };
    assert!(names(true, true).contains(&"Monitor".to_string()));
    assert!(!names(false, true).contains(&"Monitor".to_string()));
    assert!(!names(true, false).contains(&"Monitor".to_string()));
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
