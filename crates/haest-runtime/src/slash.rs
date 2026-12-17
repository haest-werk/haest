//! [`Runtime::slash`]: one line as every host resolves it. haest's own
//! commands ([`BUILTIN_COMMANDS`]) first, then the mods' (/plan is one),
//! then skills: a line naming a skill (`/review src/a.rs`) expands to that
//! skill's body and goes to the model; anything else starting with `/` is
//! sent as typed.

use haest_core::{Effort, caps::ConversationCap, error::report};
use haest_mods::CommandOutcome;
use tokio_util::sync::CancellationToken;

use crate::{Runtime, Ui, alias, refused, sandbox};

/// What a line came to ([`Runtime::slash`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Slash {
    /// Send this to the model as the turn's text.
    Send(String),
    /// Handled: nothing goes to the model.
    Done,
    /// `/exit` (or `/quit`): the host ends the conversation its own way, or
    /// says how it is ended there.
    Exit,
}

/// One of haest's own slash commands ([`BUILTIN_COMMANDS`]): what a host
/// offers to complete, and says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BuiltinCommand {
    /// Its name, without the `/`.
    pub name: &'static str,
    /// What it does, in a line.
    pub about: &'static str,
    /// What it takes after its name, when it takes anything.
    pub args: Option<&'static str>,
}

const fn builtin(
    name: &'static str,
    about: &'static str,
    args: Option<&'static str>,
) -> BuiltinCommand {
    BuiltinCommand { name, about, args }
}

/// haest's own slash commands, as [`Runtime::slash`] runs them before the
/// mods' and the skills' (`quit` is `exit`'s other name).
pub const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    builtin(
        "model",
        "Show the model, or switch to another",
        Some("provider:model | alias"),
    ),
    builtin(
        "alias",
        "List the model aliases and what each runs on now, show one, or set one (saved in your config.toml)",
        Some("[name [provider:model ...]]"),
    ),
    builtin(
        "unalias",
        "Take away a model alias you set, here and in your config.toml",
        Some("name"),
    ),
    builtin(
        "effort",
        "Show the reasoning effort, or set it",
        Some("level | default"),
    ),
    builtin(
        "budget",
        "Show the spend and its caps, or set a cap",
        Some("usd | tokens <n>"),
    ),
    builtin(
        "compact",
        "Summarize the conversation so far, to free its context window",
        None,
    ),
    builtin(
        "btw",
        "Ask a side question: answered from the conversation, kept nowhere",
        Some("question"),
    ),
    builtin("clear", "Start a fresh session", None),
    builtin(
        "loop",
        "Run a prompt again on an interval, or self-paced; list the loops, or stop them",
        Some("[interval] <prompt> | stop <id|all>"),
    ),
    builtin("skills", "List the skills, looked for again", None),
    builtin(
        "changes",
        "Show what the sandbox changed in the project",
        None,
    ),
    builtin("apply", "Write the sandbox's changes to the project", None),
    builtin(
        "disable-tool",
        "Refuse every call of a tool, kept across /clear and resume, or list the refused ones",
        Some("name"),
    ),
    builtin("enable-tool", "Take back a /disable-tool", Some("name")),
    builtin("help", "List the commands", None),
    builtin("exit", "End the conversation", None),
];

const HELP: &str = "Commands: /model [provider:model | alias], /alias [name [provider:model ...]] and /unalias <name> (model aliases, saved in your config.toml), /effort [level|default], /budget [usd | tokens <n>], /compact, /btw <question>, /clear, /loop [interval] <prompt> (list, stop <id|all>), /skills, /changes and /apply (sandbox edits to disk), /disable-tool [name] and /enable-tool <name> (refuse a tool, kept across /clear and resume), /<skill> [args], /exit";

/// What `/btw` with no question says.
pub(crate) const BTW_USAGE: &str =
    "Usage: /btw <question>. Asked beside the conversation; the answer is kept nowhere.";

/// A slash line's command name and what follows it, trimmed; None when the
/// line is no slash command.
pub(crate) fn split_command(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix('/')?;
    Some(
        rest.split_once(char::is_whitespace)
            .map_or((rest, ""), |(n, a)| (n, a.trim())),
    )
}

/// What `/btw` says when its question has no answer.
pub(crate) fn no_side_answer(why: &dyn std::error::Error) -> String {
    format!("No answer to the side question: {}", report(why))
}

impl<U: Ui + 'static> Runtime<U> {
    /// One input line as the conversation takes it: plain text passes
    /// through ([`Slash::Send`]); `/name args` runs haest's own command of
    /// that name, else a mod's, else a skill's ([`command`](Self::command)),
    /// else goes to the model as typed. What a command says goes to the
    /// [`Ui`]. `cancel` stops a command that heeds it (`/compact`'s summary
    /// call).
    pub async fn slash(&mut self, line: &str, cancel: &CancellationToken) -> Slash {
        let Some((name, args)) = split_command(line) else {
            return Slash::Send(line.to_string());
        };
        match name {
            "model" => model(self, args),
            "alias" => alias::alias(self, args).await,
            "unalias" => alias::unalias(self, args).await,
            "effort" => effort(self, args),
            "budget" => budget(self, args),
            "compact" => {
                // A failure was said to the UI; /compact has nothing more to do.
                let _ = self.compact(cancel).await;
            }
            "btw" => btw(self, args, cancel).await,
            "clear" => clear(self).await,
            // With loops off, a skill or mod of that name takes `/loop`.
            "loop" if self.loops.is_some() => return crate::loops::loop_command(self, args),
            "skills" => skills(self).await,
            "changes" => sandbox::show(self).await,
            "apply" => sandbox::apply(self).await,
            "disable-tool" => refused::disable(self, args),
            "enable-tool" => refused::enable(self, args),
            "help" => help(self),
            "exit" | "quit" => return Slash::Exit,
            _ => match self.command(name, args).await {
                // Says loops are off, rather than send `/loop` to the model.
                CommandOutcome::Unknown if name == "loop" => {
                    return crate::loops::loop_command(self, args);
                }
                CommandOutcome::Unknown => return Slash::Send(line.to_string()),
                CommandOutcome::Prompt(text) => return Slash::Send(text),
                // Handled, or an outcome newer than this crate: the mod or
                // the skill had its say.
                _ => {}
            },
        }
        Slash::Done
    }
}

fn help<U: Ui>(rt: &Runtime<U>) {
    let mods: Vec<String> = rt
        .mods()
        .commands()
        .iter()
        .map(|c| format!("/{c}"))
        .collect();
    if mods.is_empty() {
        return rt.hooks().info(HELP);
    }
    rt.hooks()
        .info(&format!("{HELP}\nFrom mods: {}", mods.join(", ")));
}

/// `/btw <question>`: the conversation's model asked beside the conversation
/// ([`AgentView::side_question`](haest_core::AgentView::side_question)); the
/// answer is said and kept nowhere. `cancel` gives the call up.
async fn btw<U: Ui>(rt: &Runtime<U>, question: &str, cancel: &CancellationToken) {
    if question.is_empty() {
        return rt.hooks().error(BTW_USAGE);
    }
    match rt.agent().view().side_question(question, &[], cancel).await {
        Ok(answer) => rt.hooks().info(&answer.response),
        Err(e) => rt.hooks().error(&no_side_answer(&e)),
    }
}

fn model<U: Ui>(rt: &mut Runtime<U>, spec: &str) {
    if spec.is_empty() {
        return rt
            .hooks()
            .info(&format!("Model: {}", rt.agent().model_spec()));
    }
    match rt.set_model_spec(spec) {
        Ok(set) if set == spec => rt.hooks().info(&format!("Model set to {set}")),
        Ok(set) => rt.hooks().info(&format!("Model set to {set} ({spec})")),
        Err(e) => rt
            .hooks()
            .error(&format!("Model not changed: {}", report(&e))),
    }
}

fn effort<U: Ui>(rt: &mut Runtime<U>, arg: &str) {
    let label = |e: Option<Effort>| e.map_or("model default", Effort::as_str).to_string();
    if arg.is_empty() {
        return rt
            .hooks()
            .info(&format!("Effort: {}", label(rt.agent().effort())));
    }
    let effort = match arg {
        "default" => None,
        _ => match arg.parse::<Effort>() {
            Ok(e) => Some(e),
            Err(_) => {
                return rt.hooks().error(&format!(
                    "Unknown effort \"{arg}\". Use off, low, medium, high, xhigh, max or default."
                ));
            }
        },
    };
    rt.set_effort(effort);
    rt.hooks().info(&format!("Effort set to {}", label(effort)));
}

/// `/budget` shows the ledger; `/budget 40` sets the USD cap; `/budget tokens 4e7` the unpriced-token cap.
fn budget<U: Ui>(rt: &mut Runtime<U>, args: &str) {
    let Some(ledger) = rt.agent().deps().shared().ledger().cloned() else {
        return rt.hooks().info("This conversation has no ledger.");
    };
    if args.is_empty() {
        return rt.hooks().info(&ledger.summary());
    }
    let (tokens, raw) = match args.split_once(char::is_whitespace) {
        Some((k, v)) if k.eq_ignore_ascii_case("tokens") => (true, v.trim()),
        _ => (false, args),
    };
    let value = raw
        .trim_start_matches('$')
        .parse::<f64>()
        .ok()
        // Tokens are whole: a fraction is refused, never cut to a smaller
        // cap (0.5 cut to 0 would remove it).
        .filter(|v| v.is_finite() && *v >= 0.0 && (!tokens || v.fract() == 0.0));
    let Some(value) = value else {
        return rt.hooks().error(&format!(
            "\"{args}\" is not a budget. Usage: /budget (show), /budget <usd>, /budget tokens <n>. 0 removes the cap."
        ));
    };
    let cap = if tokens {
        ConversationCap::UnpricedTokens(value as u64)
    } else {
        ConversationCap::Usd(value)
    };
    ledger.set_cap(cap);
    let state = ledger
        .exhausted()
        .unwrap_or_else(|| "haest can continue.".into());
    let text = format!("{} {state}", ledger.summary());
    rt.hooks().info(&text);
}

async fn clear<U: Ui>(rt: &mut Runtime<U>) {
    match rt.clear().await {
        Ok(()) => rt
            .hooks()
            .info(&format!("Started a fresh session ({}).", rt.session_id())),
        Err(e) => rt.hooks().error(&format!("Not cleared: {}", report(&e))),
    }
}

async fn skills<U: Ui>(rt: &mut Runtime<U>) {
    let found = rt.rescan_skills().await;
    let lines: Vec<String> = found
        .iter()
        .map(|s| {
            let only = if s.model_invocable {
                ""
            } else {
                " (user only)"
            };
            format!("- /{}{only}: {}", s.name, s.description)
        })
        .collect();
    if lines.is_empty() {
        rt.hooks().info("No skills found.");
    } else {
        rt.hooks().info(&format!("Skills:\n{}", lines.join("\n")));
    }
}
