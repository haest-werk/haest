//! A conversation's run, from the loaded settings to haest's exit: at this
//! terminal (a REPL, or print mode's one ask), over stdio, or as the
//! background session's own process.

use std::{io::IsTerminal, process::ExitCode, sync::Arc};

use haest::{
    config::{ControlSocket, Loaded, Spinner, TermStatus},
    runtime::{Sandbox, Ui},
    session::{Hold, Hub, HubOptions, SessionPrompter, start},
};
use tokio::task::JoinHandle;

use crate::{
    args::Cli,
    ask,
    broker::{self, BrokerLink},
    control::control_socket,
    fail,
    failed::build_failed,
    front::Front,
    mods::{CliPrompter, TermPrompter},
    palette,
    place::Place,
    print::{print_input, print_mode},
    render::{Exit, Renderer, TerminalOptions},
    repl,
    run::{self, Brakes, Session},
    stdio::{stdio_lost, stdio_mode},
    term::{self, Runtime, TermUi},
    waits,
};

/// How the conversation is driven, settled before it is built.
struct How {
    stdio: bool,
    /// The background session's id, in its own process: its terminal is
    /// whoever attaches.
    daemon: Option<String>,
    /// Print mode's ask; None for the REPL, stdio and the background.
    input: Option<String>,
    /// The REPL draws the TUI's pane.
    pane: bool,
}

/// The conversation's run: what the flags ask is checked, then it is built,
/// served until it ends, and closed.
pub(crate) async fn run(cli: &Cli, mut loaded: Loaded) -> ExitCode {
    let args = &cli.args;
    let stdio = loaded.config.stdio;
    let daemon = args.daemon();
    let print =
        !stdio && daemon.is_none() && (args.print || args.json || !std::io::stdin().is_terminal());
    #[cfg(feature = "daemon")]
    if let Some(code) = crate::daemon::route(args, &mut loaded, stdio, print).await {
        return code;
    }
    #[cfg(not(feature = "daemon"))]
    if loaded.config.background_session && !stdio && !print {
        let note = "background_session is on, but this haest was built without its daemon feature: the conversation runs in this terminal";
        loaded.notes.push(note.into());
    }
    if stdio && (args.print || args.json || args.prompt_text().is_some()) {
        return fail(
            2,
            "--stdio takes its requests on stdin: no prompt, -p or --json with it",
        );
    }
    let front = match () {
        () if stdio => Front::Stdio,
        () if args.json => Front::Json,
        () if print => Front::Print,
        () if daemon.is_some() => Front::Background,
        () => Front::Terminal,
    };
    front.anvil(&mut loaded.config.settings);
    let pane = pane(cli, &mut loaded, front);
    // What print mode asks, read before the build: with nothing to ask, the
    // run fails having created no session. A pipe on stdin is read before
    // the stream opens, so the terminal is queried its background
    // (`palette::install`) only once what wrote the pipe is done; keys at
    // the terminal after it, so its notes show before they are typed.
    let needs = args.wake.needs(loaded.config.settings.durable);
    let resuming = args.resume.is_some() && loaded.config.settings.durable;
    let read = || print_input(args, resuming);
    let piped = print && needs.is_ok() && !std::io::stdin().is_terminal();
    let early = piped.then(read);
    let stream = Stream::open(cli, &loaded, daemon.clone(), stdio);
    if let Err(why) = needs {
        return stream.ended(2, why).await;
    }
    let input = match early.or_else(|| print.then(read)) {
        Some(None) => {
            let why = "nothing to ask: give a prompt, or pipe one on stdin";
            return stream.ended(2, why).await;
        }
        asked => asked.flatten(),
    };
    let how = How {
        stdio,
        daemon,
        input,
        pane,
    };
    serve(cli, loaded, stream, how).await
}

/// Whether the REPL draws the TUI's pane (`ui = "tui"`): never over stdio,
/// in print mode or in the background, where a `--ui tui` flag gets a note
/// why; nor at a terminal that cannot show it, which gets one too.
fn pane(cli: &Cli, loaded: &mut Loaded, front: Front) -> bool {
    match crate::tui::choose(
        loaded.config.ui,
        cli.given("ui"),
        front.always_lines(),
        crate::tui::terminal(),
    ) {
        crate::tui::Drawing::Pane => true,
        crate::tui::Drawing::Lines(note) => {
            loaded.notes.extend(note);
            false
        }
    }
}

/// The conversation built from `loaded` and served the way `how` says until
/// it ends, then closed.
async fn serve(cli: &Cli, loaded: Loaded, stream: Stream, how: How) -> ExitCode {
    let args = &cli.args;
    // Print mode's last turn stays for the human to find; the REPL is left.
    let exit = if how.input.is_some() {
        Exit::Finished
    } else {
        Exit::Quit
    };
    let _exiting = Exiting(stream.ui.clone(), exit);
    // SIGTERM, SIGHUP and SIGQUIT end haest with the tools it runs ended
    // first, then the terminal's record cleared (`signals.rs`): under tmux
    // the terminal outside never sees haest exit, so a `working` left
    // behind would stay. A background session's own process handles those
    // signals itself (`daemon/host.rs`).
    if how.daemon.is_none() {
        let ui = stream.ui.clone();
        crate::signals::on_end(move || ui.exit_status(Exit::Quit));
    }
    let (control, control_dir) = (loaded.config.control_socket, loaded.config.control_dir());
    let broker = BrokerLink::of(&loaded);
    let peers = peers_answer(control, broker.as_ref());
    let prompter = stream.prompter(how.stdio || how.daemon.is_some(), args.json, peers);
    let durable = loaded.config.settings.durable;
    let inputs = haest::runtime_inputs(loaded);
    let built = haest::runtime::build(inputs, stream.ui.clone(), prompter, cli.build_options());
    let mut rt = match built.await {
        Ok(rt) => rt,
        Err(e) => return stream.ended(2, build_failed(e)).await,
    };
    let (input, hub, ui) = (how.input.as_deref(), &stream.hub, &stream.ui);
    let watch = match waits::before_turns(&mut rt, &args.wake, input, hub).await {
        Ok(watch) => watch,
        Err((code, why)) => return stream.ended(code, why).await,
    };
    let brakes = Arc::new(Brakes::of(&rt, durable));
    // Held here, the sandbox lives until haest exits, also when a peer
    // closes the conversation first.
    let sandbox = Sandbox::of(&rt);
    let session = start(rt, hub.clone());
    // In the background no Ctrl+C comes: SIGINT and SIGTERM stop it (serve).
    let interrupts = how.daemon.is_none().then(|| {
        let stream = hub.subscribe(hub.last_seq());
        run::watch_interrupts(brakes.clone(), stream, ui.term.clone())
    });
    // The background session opens its own socket, whatever the setting.
    let _control = match how.daemon {
        Some(_) => None,
        None => control_socket(&session, (control, control_dir.clone()), ui),
    };
    let link = broker.and_then(|broker| broker.attach(&session, ui));
    // The REPL quits with the session held: what waits never starts.
    let (code, held) = match input {
        #[cfg(feature = "daemon")]
        _ if how.daemon.is_some() => {
            let code = crate::daemon::serve(&session, ui, &control_dir, args.prompt_text()).await;
            (code, None)
        }
        _ if how.stdio => (stdio_mode(&session, ui).await, None),
        Some(input) => {
            let on = (&*brakes, hub);
            let code = print_mode(&session, on, input, ui, sandbox.as_ref(), watch).await;
            (code, None)
        }
        None => match repl::repl(&session, ui, args.prompt_text(), sandbox.clone(), how.pane).await
        {
            Ok(hold) => (ExitCode::SUCCESS, Some(hold)),
            Err(e) => (fail(1, e), None),
        },
    };
    let lost = sandbox.as_ref().filter(|_| how.stdio);
    close(&session, held, lost, stream, link, interrupts).await;
    code
}

/// What haest stops is said; then the session closes the conversation (MCP
/// servers, the session file) and its stream, which the terminal shows to
/// its end. Over stdio, what the sandbox could not apply (`lost`) is said;
/// the broker `link` hands over the last frames; the `interrupts` watch
/// stops.
async fn close(
    session: &Session,
    held: Option<Hold>,
    lost: Option<&Sandbox>,
    stream: Stream,
    link: Option<JoinHandle<()>>,
    interrupts: Option<JoinHandle<()>>,
) {
    let _ = session
        .with(|rt| Box::pin(async move { shutdown(rt).await }))
        .await;
    session.close().await;
    drop(held);
    if let Some(sandbox) = lost {
        stdio_lost(&stream.ui, sandbox).await;
    }
    broker::drain(link).await;
    if let Some(shown) = stream.shown {
        let _ = shown.await;
    }
    if let Some(interrupts) = interrupts {
        interrupts.abort();
    }
}

/// Tells the terminal's status haest exits, as it says, once dropped: after
/// the run's close (the terminal has shown its stream), or as a panic
/// unwinds through the run.
struct Exiting(Arc<TermUi>, Exit);

impl Drop for Exiting {
    fn drop(&mut self) {
        self.0.exit_status(self.1);
    }
}

/// The conversation's stream, opened first: what the build says is in it,
/// and the terminal shows it (over stdio, the parent reads it from the
/// start; in the background, the log has it).
struct Stream {
    hub: Hub,
    ui: Arc<TermUi>,
    /// The terminal showing it; None over stdio.
    shown: Option<JoinHandle<()>>,
}

impl Stream {
    /// The stream, with `loaded`'s notes said in it. A background session's
    /// id is the one it was started under (`daemon`), whose socket the
    /// starter waits for. Where haest draws in color, it draws in the
    /// `theme` setting's palette from here on, and says when it cannot.
    fn open(cli: &Cli, loaded: &Loaded, daemon: Option<String>, stdio: bool) -> Self {
        let opts = HubOptions {
            ring: loaded.config.event_ring,
            ..HubOptions::default()
        };
        let sid = daemon.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let hub = Hub::new_with_options(sid, opts);
        let config = &loaded.config;
        let term = Renderer::terminal(TerminalOptions {
            json: cli.args.json,
            spinner: config.spinner == Spinner::Auto,
            markdown: config.markdown,
            program_status: !stdio && config.term_status == TermStatus::Auto,
        })
        .at_place(Place::of(
            config.settings.cwd.clone(),
            &config.settings.home,
        ));
        // The theme's colors, where haest draws in color; `install` queries
        // the terminal only where stderr is the one drawn on.
        let drawn = !cli.args.json && !stdio && term.draws_color();
        let theme = drawn.then(|| palette::install(&config.theme, &config.settings));
        let ui = TermUi::with_hub(term, hub.clone()).with_sources(loaded.resolved.clone());
        let ui = Arc::new(if stdio { ui.over_stdio() } else { ui });
        let shown = (!stdio).then(|| term::show(&ui, hub.subscribe(0)));
        let theme = theme.flatten();
        loaded.notes.iter().chain(&theme).for_each(|n| ui.warn(n));
        Self { hub, ui, shown }
    }

    /// Who answers approval asks: over stdio or in the background
    /// (`alone`), the session's peers; at a terminal, the terminal, and the
    /// peers as well when they may answer (`peers`).
    fn prompter(&self, alone: bool, json: bool, peers: bool) -> CliPrompter {
        if alone {
            return CliPrompter::Session(SessionPrompter::new(self.hub.clone()));
        }
        let interactive = ask::interactive(json);
        let term = TermPrompter::new(self.ui.clone(), interactive);
        if interactive.is_ok() && peers {
            CliPrompter::Shared(term, SessionPrompter::new(self.hub.clone()))
        } else {
            CliPrompter::Term(term)
        }
    }

    /// A run that ends before its session starts: the stream closes, the
    /// terminal shows what it holds, then [`fail`] says why.
    async fn ended(self, code: u8, why: impl std::fmt::Display) -> ExitCode {
        self.hub.close();
        if let Some(shown) = self.shown {
            let _ = shown.await;
        }
        fail(code, why)
    }
}

/// A peer may answer approval asks: the control socket or the broker link
/// gives `command` access. A run at a terminal then asks both.
fn peers_answer(control: ControlSocket, broker: Option<&BrokerLink>) -> bool {
    matches!(control, ControlSocket::Command) || broker.is_some_and(BrokerLink::answers_asks)
}

/// haest is exiting: what it started stopped (the background jobs' process
/// groups gone before the runtime shuts down) and the session on disk, each
/// stop said.
async fn shutdown(rt: &Runtime) {
    let stopped = rt.shut_down().await;
    let said: [(usize, StopLine); 6] = [
        (stopped.programs, |n| {
            let programs = count(n, "Code program");
            format!("Stopped {programs} running in the background.")
        }),
        (stopped.subagents, |n| {
            format!("Stopped {}.", count(n, "subagent"))
        }),
        (stopped.jobs, |n| {
            format!("Killed {}.", count(n, "background job"))
        }),
        (stopped.released, |n| {
            let jobs = count(n, "background job");
            format!("Left {jobs} running for this turn's resume (--resume).")
        }),
        (stopped.suspended, |n| {
            let agents = count(n, "subagent");
            format!("Suspended {agents}: each goes on at this turn's resume (--resume).")
        }),
        (stopped.suspended_programs, |n| {
            let programs = count(n, "Code program");
            format!(
                "Suspended {programs} running in the background: each runs again at this turn's resume (--resume)."
            )
        }),
    ];
    for (n, line) in said.into_iter().filter(|(n, _)| *n > 0) {
        rt.hooks().info(&line(n));
    }
}

/// The line [`shutdown`] says for one kind of stop, from how many stopped.
type StopLine = fn(usize) -> String;

/// `1 background job`, `2 background jobs`.
fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}
