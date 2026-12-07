//! `haest attach`: a background session in this terminal, over its control
//! socket. It opens on the conversation so far and how it stands (the
//! first frame, [`first`]: its history, then what the stream's ring holds,
//! a turn that runs from its start), then its stream shows as it goes by;
//! a line typed goes to it as a person's input, slash commands included
//! (the session resolves them, `daemon/slash.rs`); an approval it asks is
//! answered on the prompt's next line. Ctrl+C stops the turn that runs,
//! and in a background session the /compact that runs ([`Host`]).
//! Ctrl+D or /detach leaves it running, /stop ends it. Several terminals
//! may attach to one session, each seeing the others' input. An answer's
//! ANVIL blocks are drawn and never asked here: it says so, and a reply
//! goes in the human's words.

mod first;
mod follow;
mod view;

use std::{
    path::Path,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use haest::{
    config::{Config, Loaded},
    core::error::report,
    session::Body,
    transport::{UnixPeer, connect_session, running_sessions},
    wire::{Access, Control, Level, Outbound, Request},
};
use rustyline::error::ReadlineError;
use tokio::sync::{mpsc, watch};

use self::{
    follow::Following,
    view::{Host, Line, View},
};
use crate::{
    ctl::connect,
    palette,
    place::Place,
    prompt::Prompt,
    render::{Renderer, TerminalOptions, inert},
    say::errln,
    short,
    tui::{self, Drawing},
};

/// How long /stop waits for the session to end.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// The commands this prompt takes itself, for Tab in the pane (the session
/// resolves the rest).
const OWN_WORDS: [&str; 4] = ["detach", "expand", "help", "stop"];

/// What this prompt takes; the session's own commands follow (`/help`).
const HELP: &str = "Here: Ctrl+D or /detach leaves the session running, /stop ends it, Ctrl+C stops the turn that runs (in a background session, a /compact too), y / a / n answer an approval, /expand (Ctrl+O in the TUI) shows the last tool output cut short, whole. The session's commands:";

pub(crate) async fn run(id: Option<&str>, loaded: &Loaded) -> ExitCode {
    let dir = loaded.config.control_dir();
    let history = loaded.config.settings.data_dir.join("history");
    // The terminal attached is interactive: the pane if the setting says so.
    let drawing = tui::choose(loaded.config.ui, false, None, tui::terminal());
    let done = match pick(&dir, id).await {
        Ok((peer, _)) if peer.access() != Access::Command => Err(format!(
            "that session may only be watched: haest ctl events {} --follow",
            short(&peer.hello().sid)
        )),
        Ok((peer, host)) => attached(peer, host, &history, &loaded.config, drawing)
            .await
            .map_err(|e| report(&*e)),
        Err(why) => Err(why),
    };
    match done {
        Ok(said) => {
            errln!("{}", inert(&said));
            ExitCode::SUCCESS
        }
        Err(why) => {
            errln!("haest: {}", inert(&why));
            ExitCode::FAILURE
        }
    }
}

/// The session `id` names, else the one background session running here;
/// and who runs its slash commands.
async fn pick(dir: &Path, id: Option<&str>) -> Result<(UnixPeer, Host), String> {
    if let Some(id) = id {
        let peer = connect(dir, id).await?;
        let host = host_of(dir, &peer.hello().sid).await;
        return Ok((peer, host));
    }
    let found: Vec<_> = running_sessions(dir)
        .await
        .into_iter()
        .filter(|r| r.discovery.detached)
        .collect();
    match found.as_slice() {
        [] => Err("no background session runs here: haest --bg starts one".into()),
        [one] => connect_session(dir, &one.discovery.sid)
            .await
            .map(|peer| (peer, Host::Background))
            .map_err(|e| report(&e)),
        many => {
            let rows: Vec<String> = many
                .iter()
                .map(|r| {
                    let sid = short(&r.discovery.sid);
                    format!("  {sid}  {}  session {}", r.model_spec(), r.session())
                })
                .collect();
            Err(format!(
                "{} background sessions run here: name one (haest attach <id>)\n{}",
                many.len(),
                rows.join("\n")
            ))
        }
    }
}

/// Who runs the slash commands of the session `sid` served in `dir`: its
/// discovery file says whether it is a background session. One no longer
/// found is taken for a terminal's, so no stop key is shown that does
/// nothing.
async fn host_of(dir: &Path, sid: &str) -> Host {
    let found = running_sessions(dir).await;
    let background = (found.iter()).any(|r| r.discovery.sid == sid && r.discovery.detached);
    if background {
        Host::Background
    } else {
        Host::Terminal
    }
}

/// The terminal attached to `peer`, a session `host` runs, until the human
/// leaves (what to say then) or the session ends; markdown and the theme as
/// `config` says, and drawn as `drawing` says: in the TUI's pane or as
/// lines (with why, at a terminal that cannot show the pane `ui = "tui"`
/// asked for). Paths are named from where this terminal is.
async fn attached(
    mut peer: UnixPeer,
    host: Host,
    history: &Path,
    config: &Config,
    drawing: Drawing,
) -> anyhow::Result<String> {
    let sid = short(&peer.hello().sid).to_string();
    let session = match &peer.hello().body {
        Body::Wire(Outbound::Hello(hello)) => hello.session.clone(),
        _ => String::new(),
    };
    // No spinner: the prompt stays open while turns run, and holds the last
    // row.
    let opts = TerminalOptions {
        markdown: config.markdown,
        ..TerminalOptions::default()
    };
    let place = Place::of(config.settings.cwd.clone(), &config.settings.home);
    let mut term = Renderer::terminal(opts).watching().at_place(place);
    if host == Host::Terminal {
        term.compaction_elsewhere();
    }
    // The theme's colors, where haest draws in color; `install` queries the
    // terminal only where stderr is the one drawn on.
    if term.draws_color()
        && let Some(note) = palette::install(&config.theme, &config.settings)
    {
        term.notice(Level::Warning, &note);
    }
    let term = Arc::new(Mutex::new(term));
    // Asked before anything else is: the snapshot's call reads up to its
    // reply, and would drop another's that came first.
    let first = first::ask(&mut peer, host).await?;
    // Its reply names the ANVIL kinds the session asks (it waits for a
    // running turn to end).
    let inventory_request = peer.send(Request::Inventory).await?;
    let view = Arc::new(Mutex::new(View::new(inventory_request, host)));
    let left = Arc::new(AtomicBool::new(false));
    let (ended_tx, mut ended) = watch::channel(false);
    let (tx, rx) = mpsc::channel(16);
    if let Drawing::Lines(Some(note)) = &drawing {
        term.lock().unwrap().notice(Level::Warning, note);
    }
    // The prompt opens before the stream is followed: the pane's start
    // holds the terminal raw while it asks the terminal about itself, and
    // a line drawn meanwhile loses its carriage returns.
    let prompt = Prompt::open(&term, Some(history), drawing == Drawing::Pane)?;
    prompt.commands(OWN_WORDS.iter().map(|w| (*w).to_owned()).collect());
    let following = Following {
        term: term.clone(),
        view: view.clone(),
        left: left.clone(),
        first,
    };
    let follow = tokio::spawn(following.run(peer, rx, ended_tx));
    let stdin = tokio::sync::Mutex::new(());
    let detached = format!(
        "Detached from {sid}: it goes on. haest attach {sid} comes back to it, haest ctl stop {sid} ends it."
    );
    let ended_text = "The background session has ended.".to_string();
    let said = loop {
        if *ended.borrow() {
            break ended_text;
        }
        let line = prompt.read(&term, &stdin).await?;
        if *ended.borrow() {
            break ended_text;
        }
        // With the line typed, for input this terminal does not write again.
        let request = match line {
            Ok(typed) if typed.trim().is_empty() => continue,
            Ok(typed) => {
                prompt.remember(&typed);
                let line = view.lock().unwrap().line(&typed);
                match line {
                    Line::Detach => break detached,
                    Line::Stop => {
                        left.store(true, Ordering::Relaxed);
                        let _ = tx.send((Request::Control(Control::Close), None)).await;
                        let _ = tokio::time::timeout(STOP_WAIT, ended.wait_for(|e| *e)).await;
                        break format!(
                            "Stopped {sid}: its session is saved (haest --resume {session} goes on with it)."
                        );
                    }
                    Line::Help => {
                        term.lock().unwrap().notice(Level::Info, HELP);
                        (Request::turn("/help"), None)
                    }
                    Line::Expand => {
                        term.lock().unwrap().expand();
                        continue;
                    }
                    Line::Answer { ask, answer } => (Request::ApprovalAnswer { ask, answer }, None),
                    Line::Send(text) => (Request::turn(text.clone()), Some(text)),
                }
            }
            Err(ReadlineError::Interrupted) => {
                let Some(stopping) = view.lock().unwrap().stops() else {
                    continue;
                };
                term.lock().unwrap().notice(Level::Info, stopping);
                (Request::Control(Control::Interrupt), None)
            }
            Err(ReadlineError::Eof) => break detached,
            Err(e) => return Err(e.into()),
        };
        if tx.send(request).await.is_err() {
            break ended_text;
        }
    };
    left.store(true, Ordering::Relaxed);
    // The follow ends with its requests, and the connection with it.
    drop(tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), follow).await;
    prompt.save(history);
    prompt.close().await;
    Ok(said)
}
