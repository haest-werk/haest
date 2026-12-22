//! The slash commands and skills a conversation answers, with what each says
//! of itself ([`of`]): the `commands` request's reply.

use haest_core::skills::Skill;
use haest_mods::Mod;
use haest_wire::{CommandFrom, CommandInfo, Commands, SkillInfo, SkillSource};

use crate::{BUILTIN_COMMANDS, Runtime, Ui, slash::canonical};

/// `rt`'s commands, as [`Runtime::slash`] runs them: haest's own
/// ([`BUILTIN_COMMANDS`]) in their order, then each mod's that no command of
/// haest's takes, as its mod describes it ([`Mod::command_help`]); and every
/// skill found, the ones only the model may pick included, and one a
/// command of the same name takes as not a person's to run.
pub(crate) fn of<U: Ui>(rt: &Runtime<U>) -> Commands {
    let (mods, found) = (rt.mods(), rt.skills().list());
    // With loops or automations off, a mod's or a skill's command of that
    // name runs in place of haest's.
    let theirs_when = |name: &'static str, off: bool| {
        let taken = mods.has_command(name) || found.iter().any(|s| s.name == name);
        (off && taken).then_some(name)
    };
    let given_way = [
        theirs_when("loop", rt.loops.is_none()),
        theirs_when("automations", !rt.has_automations()),
    ];
    let haest_runs = |name: &str| {
        let own = (BUILTIN_COMMANDS.iter()).any(|c| c.name == canonical(name));
        own && !(given_way.contains(&Some(name)))
    };
    let own = (BUILTIN_COMMANDS.iter().filter(|c| haest_runs(c.name))).map(|c| {
        let mut info = CommandInfo::new(c.name, CommandFrom::Haest).with_about(c.about);
        info.args = c.args.map(String::from);
        info
    });
    let theirs = mods.commands().into_iter().filter(|n| !haest_runs(n));
    let theirs = theirs.map(|name| {
        let help = Mod::command_help(mods, &name);
        let mut info = CommandInfo::new(name, CommandFrom::Mod);
        if let Some(help) = help {
            info.about = Some(help.about);
            info.args = help.args;
        }
        info
    });
    let skills = found.into_iter().map(|s| {
        let shadowed = haest_runs(&s.name) || mods.has_command(&s.name);
        skill(s, shadowed)
    });
    Commands::new(own.chain(theirs), skills)
}

/// `found` as the wire lists it; `shadowed` when a command of its name runs
/// in its place, so no person can run it.
fn skill(found: Skill, shadowed: bool) -> SkillInfo {
    // A source haest-core adds later is claimed as nobody's own.
    let source = found
        .source
        .as_str()
        .parse()
        .unwrap_or(SkillSource::Project);
    let mut info = SkillInfo::new(found.name, source, found.description)
        .with_user_invocable(found.user_invocable && !shadowed)
        .with_model_invocable(found.model_invocable);
    info.plugin = found.plugin;
    info.argument_hint = found.argument_hint;
    info.allowed_tools = found.allowed_tools;
    let path = found.path.to_string_lossy();
    info.path = (!path.is_empty()).then(|| path.into_owned());
    info
}
