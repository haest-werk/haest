//! The slash commands and skills a conversation answers, as a peer asks for
//! them (`commands`): haest's own with what each says of itself, each mod's
//! as its mod describes it, and every skill, the model's own included, as
//! `/<name>` runs them.

use std::sync::Arc;

use async_trait::async_trait;
use haest_core::{fs::MemFs, skills::SkillSources};
use haest_mods::{CommandHelp, Mod, PLAN_COMMAND, PlanMod};
use haest_session::{Backend, Hub, start};
use haest_settings::Settings;
use haest_wire::{CommandFrom, CommandInfo, Commands, SkillInfo, SkillSource};

use super::hardcoded;
use crate::{BUILTIN_COMMANDS, BuildOptions, HubUi, RuntimeInputs, World, build, testkit::Deny};

/// A mod with these commands, describing `greet` alone.
struct Greeter(&'static [&'static str]);

#[async_trait]
impl Mod for Greeter {
    fn name(&self) -> &str {
        "greeter"
    }
    fn commands(&self) -> Vec<String> {
        self.0.iter().map(|c| c.to_string()).collect()
    }
    fn command_help(&self, name: &str) -> Option<CommandHelp> {
        (name == "greet").then(|| CommandHelp::new("Say hello").with_args("[name]"))
    }
}

/// A skill file of `name`, with these frontmatter lines.
fn skill_file(name: &str, meta: &str) -> (String, String) {
    let path = format!("/h/.claude/skills/{name}/SKILL.md");
    (path, format!("---\nname: {name}\n{meta}\n---\n\nDo it.\n"))
}

/// What a session over these skill files, with `loops` and a [`Greeter`]
/// of `mod_commands`, answers a `commands` request with.
async fn asked(
    files: &[(&str, &str)],
    loops: bool,
    mod_commands: &'static [&'static str],
) -> Commands {
    let fs = Arc::new(MemFs::from_files(
        files.iter().map(|(n, m)| skill_file(n, m)),
    ));
    let settings = Settings {
        skills: SkillSources::ALL,
        loops,
        ..hardcoded()
    };
    let hub = Hub::new("s1");
    let inputs = RuntimeInputs::new(settings, World::files(fs))
        .with_keys(super::openrouter_key())
        .with_mod(Greeter(mod_commands));
    let ui = HubUi::new(hub.clone());
    let rt = build(inputs, ui, Deny, BuildOptions::default())
        .await
        .unwrap();
    let session = start(rt, hub);
    let offered = session.commands().await.unwrap();
    session.close().await;
    offered
}

/// haest's own command `name`, as it describes itself.
fn builtin(name: &str) -> CommandInfo {
    let c = BUILTIN_COMMANDS.iter().find(|c| c.name == name).unwrap();
    let info = CommandInfo::new(c.name, CommandFrom::Haest).with_about(c.about);
    match c.args {
        Some(args) => info.with_args(args),
        None => info,
    }
}

/// `offered`'s skill `name`.
fn skill<'a>(offered: &'a Commands, name: &str) -> &'a SkillInfo {
    offered.skills.iter().find(|s| s.name == name).unwrap()
}

#[tokio::test]
async fn the_commands_list_each_command_and_skill_with_what_it_says_of_itself() {
    let files = [
        (
            "review",
            "description: reviews a change\nargument-hint: <file>\nallowed-tools: Read, Grep",
        ),
        ("tidy", "description: tidies up\nuser-invocable: false"),
    ];
    let offered = asked(&files, true, &["greet", "wave"]).await;

    let own = BUILTIN_COMMANDS.iter().map(|c| builtin(c.name));
    let plan_help = PlanMod::new().command_help(PLAN_COMMAND).unwrap();
    let plan = CommandInfo::new(PLAN_COMMAND, CommandFrom::Mod)
        .with_about(plan_help.about)
        .with_args(plan_help.args.unwrap());
    let greet = CommandInfo::new("greet", CommandFrom::Mod)
        .with_about("Say hello")
        .with_args("[name]");
    let wave = CommandInfo::new("wave", CommandFrom::Mod);
    let want: Vec<_> = own.chain([plan, greet, wave]).collect();
    assert_eq!(offered.commands, want, "haest's own, then the mods'");

    let review = SkillInfo::new("review", SkillSource::User, "reviews a change")
        .with_argument_hint("<file>")
        .with_allowed_tools(["Read", "Grep"])
        .with_path("/h/.claude/skills/review/SKILL.md");
    let tidy = SkillInfo::new("tidy", SkillSource::User, "tidies up")
        .with_user_invocable(false)
        .with_path("/h/.claude/skills/tidy/SKILL.md");
    assert_eq!(skill(&offered, "review"), &review);
    assert_eq!(skill(&offered, "tidy"), &tidy, "the model's own skill too");
    // Loops on: haest's own `loop` skill, which has no file.
    let looping = skill(&offered, "loop");
    assert_eq!(
        (looping.source, looping.path.as_ref()),
        (SkillSource::Builtin, None)
    );
}

/// A mod's command or a skill whose name a command of haest's takes never
/// runs on `/<name>` (haest's does), and a skill whose name a mod's command
/// takes neither: the command is left out, the skill is no person's to run.
#[tokio::test]
async fn a_command_or_skill_another_command_takes_is_not_offered_as_runnable() {
    let files = [
        ("help", "description: my help"),
        ("greet", "description: my greeting"),
    ];
    let offered = asked(&files, true, &["greet", "model", "quit", "spend"]).await;

    let from = |name: &str| -> Vec<CommandFrom> {
        (offered.commands.iter())
            .filter(|c| c.name == name)
            .map(|c| c.from)
            .collect()
    };
    assert_eq!(from("model"), [CommandFrom::Haest]);
    assert_eq!(from("quit"), [], "`/quit` is haest's `/exit`");
    assert_eq!(from("spend"), [], "`/spend` is haest's `/budget`");
    assert_eq!(from("greet"), [CommandFrom::Mod]);
    assert!(
        !skill(&offered, "help").user_invocable,
        "haest's /help runs"
    );
    assert!(
        !skill(&offered, "greet").user_invocable,
        "the mod's /greet runs"
    );
    assert!(skill(&offered, "greet").model_invocable);
}

/// With loops off, `/loop` is a mod's when one answers it, so haest's is
/// not offered; with none, haest's is (it says loops are off).
#[tokio::test]
async fn with_loops_off_a_mods_loop_is_offered_in_place_of_haests() {
    let offered = asked(&[], false, &["loop"]).await;
    let loops: Vec<_> = (offered.commands.iter())
        .filter(|c| c.name == "loop")
        .map(|c| c.from)
        .collect();
    assert_eq!(loops, [CommandFrom::Mod]);

    let offered = asked(&[], false, &[]).await;
    assert!(offered.commands.contains(&builtin("loop")));
}
