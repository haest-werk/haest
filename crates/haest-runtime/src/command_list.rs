//! The slash commands and skills a conversation answers, with what each says
//! of itself ([`of`]): the `commands` request's reply.

use haest_core::skills::{Skill, SkillSource as FoundIn};
use haest_wire::{CommandFrom, CommandInfo, Commands, SkillInfo, SkillSource};

use crate::{BUILTIN_COMMANDS, Runtime, Ui};

/// `rt`'s commands: haest's own ([`BUILTIN_COMMANDS`]) in their order, then
/// each mod's, as its mod describes it
/// ([`Mods::command_help`](haest_mods::Mods::command_help)); and every skill
/// found, the ones only the model may pick included.
pub(crate) fn of<U: Ui>(rt: &Runtime<U>) -> Commands {
    let own = BUILTIN_COMMANDS.iter().map(|c| {
        let mut info = CommandInfo::new(c.name, CommandFrom::Haest).with_about(c.about);
        info.args = c.args.map(String::from);
        info
    });
    let mods = rt.mods();
    let theirs = mods.commands().into_iter().map(|name| {
        let help = mods.command_help(&name);
        let mut info = CommandInfo::new(name, CommandFrom::Mod);
        if let Some(help) = help {
            info.about = Some(help.about);
            info.args = help.args;
        }
        info
    });
    let skills = rt.skills().list().into_iter().map(skill);
    Commands::new(own.chain(theirs), skills)
}

/// `found` as the wire lists it.
fn skill(found: Skill) -> SkillInfo {
    let source = match found.source {
        FoundIn::User => SkillSource::User,
        FoundIn::Plugin => SkillSource::Plugin,
        FoundIn::Builtin => SkillSource::Builtin,
        // A source haest-core adds later is claimed as nobody's own.
        _ => SkillSource::Project,
    };
    let mut info = SkillInfo::new(found.name, source, found.description)
        .with_user_invocable(found.user_invocable)
        .with_model_invocable(found.model_invocable)
        .with_path(found.path.to_string_lossy());
    info.plugin = found.plugin;
    info.argument_hint = found.argument_hint;
    info.allowed_tools = found.allowed_tools;
    info
}
