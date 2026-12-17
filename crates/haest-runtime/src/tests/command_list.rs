//! The slash commands and skills a conversation answers, as a peer asks for
//! them (`commands`): haest's own with what each says of itself, each mod's
//! as its mod describes it, and every skill, the model's own included.

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{fs::MemFs, skills::SkillSources};
use haest_mods::{CommandHelp, Mod};
use haest_session::{Hub, start};
use haest_settings::Settings;
use haest_wire::{CommandFrom, CommandInfo, SkillInfo, SkillSource};

use super::hardcoded;
use crate::{BUILTIN_COMMANDS, BuildOptions, HubUi, RuntimeInputs, World, build, testkit::Deny};

/// A mod with two commands: `greet`, which it describes, and `wave`, which
/// it does not.
struct Greeter;

#[async_trait]
impl Mod for Greeter {
    fn name(&self) -> &str {
        "greeter"
    }
    fn commands(&self) -> Vec<String> {
        vec!["greet".into(), "wave".into()]
    }
    fn command_help(&self, name: &str) -> Option<CommandHelp> {
        (name == "greet").then(|| CommandHelp::new("Say hello").with_args("[name]"))
    }
}

#[tokio::test]
async fn the_commands_list_each_command_and_skill_with_what_it_says_of_itself() {
    let fs = Arc::new(MemFs::from_files([
        (
            "/h/.claude/skills/review/SKILL.md",
            "---\nname: review\ndescription: reviews a change\nargument-hint: <file>\nallowed-tools: Read, Grep\n---\n\nReview it.\n",
        ),
        (
            "/h/.claude/skills/tidy/SKILL.md",
            "---\nname: tidy\ndescription: tidies up\nuser-invocable: false\n---\n\nTidy.\n",
        ),
    ]));
    let settings = Settings {
        skills: SkillSources::ALL,
        ..hardcoded()
    };
    let hub = Hub::new("s1");
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_keys(super::openrouter_key())
        .with_mod(Greeter);
    let rt = build(
        inputs,
        HubUi::new(hub.clone()),
        Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap();
    let plan_help = rt.mods().command_help("plan").unwrap();
    let session = start(rt, hub);

    let offered = session.commands().await.unwrap();
    session.close().await;

    let own: Vec<CommandInfo> = (BUILTIN_COMMANDS.iter())
        .map(|c| {
            let info = CommandInfo::new(c.name, CommandFrom::Haest).with_about(c.about);
            match c.args {
                Some(args) => info.with_args(args),
                None => info,
            }
        })
        .collect();
    let plan = CommandInfo::new("plan", CommandFrom::Mod)
        .with_about(plan_help.about)
        .with_args(plan_help.args.unwrap());
    let greet = CommandInfo::new("greet", CommandFrom::Mod)
        .with_about("Say hello")
        .with_args("[name]");
    let wave = CommandInfo::new("wave", CommandFrom::Mod);
    let mods = [plan, greet, wave];
    assert_eq!(
        offered.commands,
        [own, mods.to_vec()].concat(),
        "haest's own, then the mods'"
    );

    let review = SkillInfo::new("review", SkillSource::User, "reviews a change")
        .with_argument_hint("<file>")
        .with_allowed_tools(["Read", "Grep"])
        .with_path("/h/.claude/skills/review/SKILL.md");
    let tidy = SkillInfo::new("tidy", SkillSource::User, "tidies up")
        .with_user_invocable(false)
        .with_path("/h/.claude/skills/tidy/SKILL.md");
    let mut skills = offered.skills.clone();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(skills, [review, tidy], "the model's own skill too");
}
