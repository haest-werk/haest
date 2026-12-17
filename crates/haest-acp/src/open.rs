//! Opening a session (`session/new`, `session/load`, `session/resume`): the
//! host's inputs for the client's directory with the client's MCP servers
//! and haest-acp's plan mode added, the conversation built behind a session,
//! and a forwarder that tells its stream once the client knows the session.

use std::{
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use agent_client_protocol::{
    Client, Error, ErrorCode,
    v1::{
        ConnectionTo,
        schema::{
            AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate, CurrentModeUpdate,
            McpServer, SessionConfigOption, SessionId, SessionModeState, SessionUpdate,
            UnstructuredCommandInput,
        },
    },
};
use haest_core::{Message, ToolSourceRef, error::report, task_board::Task};
use haest_mods::{Mod, Mods, PlanMod, approval_preview};
use haest_runtime::{
    BUILTIN_COMMANDS, BuildError, BuildOptions, HubUi, Resume, Runtime, SessionFileError,
    SlashBackend, build,
};
use haest_session::{Hub, start};
use tokio::sync::oneshot;

use crate::{
    Setup, config,
    forward::Forwarder,
    mcp,
    permission::AcpPrompter,
    replay::replay,
    state::{Announced, Live, Relay, State},
    tell::Teller,
};

/// What the client asked to open.
pub(crate) struct Request {
    pub(crate) cwd: PathBuf,
    pub(crate) mcp_servers: Vec<McpServer>,
    /// A new session, or the saved one to go on with.
    pub(crate) resume: Resume,
    /// Tell the saved history again (`session/load`).
    pub(crate) replay: bool,
}

/// A session built, not yet told the client: the answer's parts, and what
/// follows the answer.
pub(crate) struct Opened {
    pub(crate) live: Arc<Live>,
    pub(crate) modes: SessionModeState,
    pub(crate) options: Vec<SessionConfigOption>,
    tell: Teller,
    commands: Vec<AvailableCommand>,
    ready: oneshot::Sender<()>,
}

impl Opened {
    /// After the answer: the commands, then the stream from its start.
    pub(crate) fn go(self) {
        let update = AvailableCommandsUpdate::new(self.commands);
        self.tell
            .tell(SessionUpdate::AvailableCommandsUpdate(update));
        let _ = self.ready.send(());
    }
}

/// The saved history a load tells again, read before the session starts.
struct Saved {
    history: Vec<Message>,
    tasks: Vec<Task>,
}

/// Open the session `req` asks for on `conn`.
pub(crate) async fn open(
    state: &State,
    conn: ConnectionTo<Client>,
    req: Request,
) -> Result<Opened, Error> {
    if !req.cwd.is_absolute() {
        return Err(Error::invalid_params().data("cwd must be an absolute path"));
    }
    let servers = mcp::servers(req.mcp_servers).map_err(|why| Error::invalid_params().data(why))?;
    let setup = Setup::new(&req.cwd);
    let inputs = state
        .conversations
        .inputs(&setup)
        .await
        .map_err(|e| Error::new(ErrorCode::INTERNAL_ERROR, report(&*e)))?;
    let mut all = inputs.mcp_servers().to_vec();
    all.extend(servers);

    // The prompter and plan mode are made before the conversation, which
    // takes them; they reach the client once it is built.
    let teller: Arc<OnceLock<Teller>> = Arc::default();
    let plan_on = Arc::new(AtomicBool::new(false));
    let plan = PlanMod::new().with_listener({
        let (teller, plan_on) = (teller.clone(), plan_on.clone());
        move |on| {
            plan_on.store(on, Ordering::SeqCst);
            if let Some(tell) = teller.get() {
                let mode = if on {
                    config::PLAN_MODE
                } else {
                    config::DEFAULT_MODE
                };
                tell.tell(SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new(
                    mode,
                )));
            }
        }
    });
    let inputs = inputs.with_mcp_servers(all).with_plan(plan);
    let hub = Hub::new(state.stream_id());
    let sub = hub.subscribe(0);
    let (told, relay) = Relay::channel();
    let announced = Announced::default();
    let prompter = AcpPrompter {
        tell: teller.clone(),
        hub: hub.clone(),
        relay: relay.clone(),
        announced: announced.clone(),
    };
    let opts = BuildOptions::default().with_resume(req.resume);
    let rt = build(inputs, HubUi::new(hub.clone()), prompter, opts)
        .await
        .map_err(build_failed)?;

    let id = SessionId::from(rt.session_id());
    let tell = Teller {
        conn,
        session: id.clone(),
        caps: state.caps(),
    };
    let _ = teller.set(tell.clone());
    let tools: ToolSourceRef = rt.agent().deps().tools().clone();
    let board = rt.board().clone();
    let cwd = rt.hooks().settings().cwd.clone();
    let model_spec = rt.agent().model_spec().to_string();
    let effort = rt.agent().effort();
    let commands = commands(&rt);
    let saved = req.replay.then(|| Saved {
        history: rt.agent().history().to_vec(),
        tasks: board.list(),
    });
    let ui = HubUi::new(hub.clone());
    let session = start(rt, hub);
    let backend = SlashBackend::new(session.clone(), ui, crate::prompt::NO_EXIT);

    if let Some(saved) = saved {
        replay(&tell, &saved.history, &saved.tasks, &tools, &cwd);
    }
    let (ready, go) = oneshot::channel();
    let shown = (model_spec.clone(), effort.map(|e| e.as_str().to_string()));
    let told_plan = crate::translate::plan(&board.list());
    let forwarder = Forwarder::new(tell.clone(), tools, cwd, announced, shown, told_plan);
    let forward = tokio::spawn(forwarder.run(sub, go, told));
    let live = Arc::new(Live {
        id,
        session,
        backend,
        relay,
        forward,
    });
    Ok(Opened {
        live,
        modes: config::modes(plan_on.load(Ordering::SeqCst)),
        options: config::options(&model_spec, effort),
        tell,
        commands,
        ready,
    })
}

/// Why the conversation could not be built, as the client's error: a saved
/// session that is not there is a resource not found.
fn build_failed(e: BuildError) -> Error {
    let code = match &e {
        BuildError::SessionFile(SessionFileError::NotFound { .. }) => ErrorCode::RESOURCE_NOT_FOUND,
        _ => ErrorCode::INTERNAL_ERROR,
    };
    Error::new(code, report(&e))
}

/// The slash commands the client offers: `/compact`, the mods' commands
/// (`/plan` is one) and the skills a person may call.
fn commands(rt: &Runtime<HubUi>) -> Vec<AvailableCommand> {
    let args =
        |hint: &str| AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(hint));
    // A client ends a session itself: haest's /exit is not offered here.
    let own = BUILTIN_COMMANDS.iter().filter(|c| c.name != "exit");
    let mut out: Vec<AvailableCommand> = own
        .map(|c| {
            let command = AvailableCommand::new(c.name, c.about);
            match c.args {
                Some(hint) => command.input(args(hint)),
                None => command,
            }
        })
        .collect();
    let mods = rt.mods();
    out.extend(mods.commands().iter().map(|name| mod_command(mods, name)));
    for skill in rt.skills().list().into_iter().filter(|s| s.user_invocable) {
        let hint = skill.argument_hint.as_deref().unwrap_or("arguments");
        out.push(offered(&skill.name, &skill.description, hint));
    }
    out
}

/// The mods' command `name`, as its mod describes it
/// ([`Mod::command_help`]); one whose mod says nothing is "A mod's
/// command", taking "arguments".
fn mod_command(mods: &Mods, name: &str) -> AvailableCommand {
    let help = Mod::command_help(mods, name);
    let about = help
        .as_ref()
        .map_or("A mod's command", |h| h.about.as_str());
    let hint = help.as_ref().and_then(|h| h.args.as_deref());
    offered(name, about, hint.unwrap_or("arguments"))
}

/// A command a mod or a skill offers: its `name`, what it does (`about`)
/// and its input's `hint`, each [`approval_preview`] as a call's title is (a
/// project's skill file or mod may say anything). A name holding a
/// character it escapes is offered as its escape, which names no command.
fn offered(name: &str, about: &str, hint: &str) -> AvailableCommand {
    let hint = UnstructuredCommandInput::new(approval_preview(hint));
    let command = AvailableCommand::new(approval_preview(name), approval_preview(about));
    command.input(AvailableCommandInput::Unstructured(hint))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A skill's name, description and input hint are its file's words (a
    /// project's skill may say anything), and the client lists them as
    /// commands: what could hide or reorder part of them shows as its
    /// escape, as a call's title does.
    #[test]
    fn an_offered_command_shows_what_could_hide_part_of_it() {
        let command = offered("deploy\u{202e}x", "Ships \u{202e}it", "env\u{3164}");
        let said = serde_json::to_string(&command).unwrap();
        assert!(!said.contains(['\u{202e}', '\u{3164}']), "{said}");
        assert_eq!(said.matches(r"\\u{202e}").count(), 2, "{said}");
        assert!(said.contains(r"\\u{3164}"), "{said}");
    }

    /// A host that shows the human nothing and denies every ask.
    struct Silent;

    #[async_trait::async_trait]
    impl haest_mods::ModUi for Silent {
        async fn ask(
            &self,
            _: haest_mods::ApprovalRequest,
            _: &tokio_util::sync::CancellationToken,
        ) -> haest_mods::ApprovalDecision {
            haest_mods::ApprovalDecision::Deny
        }
        fn info(&self, _: &str) {}
    }

    /// `/plan` is offered with what plan mode itself says of it (its
    /// words and its input's hint), not words of the client's own.
    #[test]
    fn plans_command_is_offered_as_plan_mode_describes_it() {
        use haest_core::workspace::WorkspaceMode;
        use haest_mods::{ModEnv, PLAN_COMMAND};

        let env = ModEnv::new("/project", WorkspaceMode::Sandbox, Silent);
        let mods = Mods::new(env, [PlanMod::new()]);
        let help = PlanMod::new().command_help(PLAN_COMMAND).unwrap();
        let command = serde_json::to_value(mod_command(&mods, PLAN_COMMAND)).unwrap();
        assert_eq!(command["description"], help.about.as_str(), "{command}");
        assert_eq!(
            command["input"]["hint"],
            help.args.unwrap().as_str(),
            "{command}"
        );
    }
}
