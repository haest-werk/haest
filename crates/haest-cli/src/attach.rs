//! `haest attach`: a background session in this terminal, over its control
//! socket. Its stream shows as it goes by, from what the session still
//! holds (a turn that runs shows from its start); a line typed goes to it as
//! a person's input, slash commands included (the session resolves them,
//! `daemon/slash.rs`); an approval it asks is answered on the prompt's next
//! line. Ctrl+C stops the turn that runs. Ctrl+D or /detach leaves it
//! running, /stop ends it. Several terminals may attach to one session,
//! each seeing the others' input. An answer's ANVIL blocks are drawn and
//! never asked here: it says so, and a reply goes in the human's words.

mod view;

use std::{
    path::Path,
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use haest::{
    config::{Config, Loaded},
    core::error::report,
    session::{Body, Frame},
    transport::{TransportError, UnixPeer, connect_session, running_sessions},
    wire::{Access, Control, Level, Outbound, Request},
};
use rustyline::error::ReadlineError;
use tokio::sync::{mpsc, watch};

use self::view::{Line, Shown, View};
use crate::{
    ctl::connect,
    palette,
    place::Place,
    prompt::Prompt,
    render::{Renderer, TerminalOptions, inert},
    say::errln,
    short,
    term::Term,
    tui::{self, Drawing},
};

/// How long /stop waits for the session to end.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// The commands this prompt takes itself, for Tab in the pane (the session
/// resolves the rest).
const OWN_WORDS: [&str; 4] = ["detach", "expand", "help", "stop"];

/// What this prompt takes; the session's own commands follow (`/help`).
const HELP: &str = "Here: Ctrl+D or /detach leaves the session running, /stop ends it, Ctrl+C stops the turn that runs, y / a / n answer an approval, /expand (Ctrl+O in the TUI) shows the last tool output cut short, whole. The session's commands:";

pub(crate) async fn run(id: Option<&str>, loaded: &Loaded) -> ExitCode {
    let dir = loaded.config.control_dir();
    let history = loaded.config.settings.data_dir.join("history");
    // The terminal attached is interactive: the pane if the setting says so.
    let drawing = tui::choose(loaded.config.ui, false, None, tui::terminal());
    let done = match pick(&dir, id).await {
        Ok(peer) if peer.access() != Access::Command => Err(format!(
            "that session may only be watched: haest ctl events {} --follow",
            short(&peer.hello().sid)
        )),
        Ok(peer) => attached(peer, &history, &loaded.config, drawing)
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

/// The session `id` names, else the one background session running here.
async fn pick(dir: &Path, id: Option<&str>) -> Result<UnixPeer, String> {
    if let Some(id) = id {
        return connect(dir, id).await;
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

/// The terminal attached to `peer` until the human leaves (what to say
/// then) or the session ends; markdown and the theme as `config` says, and
/// drawn as `drawing` says: in the TUI's pane or as lines (with why, at a
/// terminal that cannot show the pane `ui = "tui"` asked for). Paths are
/// named from where this terminal is.
async fn attached(
    mut peer: UnixPeer,
    history: &Path,
    config: &Config,
    drawing: Drawing,
) -> anyhow::Result<String> {
    let sid = short(&peer.hello().sid).to_string();
    let (session, model) = match &peer.hello().body {
        Body::Wire(Outbound::Hello {
            session,
            model_spec,
            ..
        }) => (session.clone(), model_spec.clone()),
        _ => (String::new(), String::new()),
    };
    // No spinner: the prompt stays open while turns run, and holds the last
    // row.
    let opts = TerminalOptions {
        markdown: config.markdown,
        ..TerminalOptions::default()
    };
    let place = Place::of(config.settings.cwd.clone(), &config.settings.home);
    let mut term = Renderer::terminal(opts).watching().at_place(place);
    // The theme's colors, where haest draws in color; `install` queries the
    // terminal only where stderr is the one drawn on.
    if term.draws_color()
        && let Some(note) = palette::install(&config.theme, &config.settings)
    {
        term.notice(Level::Warning, &note);
    }
    let term = Arc::new(Mutex::new(term));
    term.lock().unwrap().notice(
        Level::Info,
        &format!(
            "Attached to {sid} (session {session}, {model}). Ctrl+D detaches and it goes on, /stop ends it, /help for more."
        ),
    );
    // Its reply names the ANVIL kinds the session asks (it waits for a
    // running turn to end).
    let inventory_request = peer.send(Request::Inventory).await?;
    let view = Arc::new(Mutex::new(View::new(inventory_request)));
    let left = Arc::new(AtomicBool::new(false));
    let (ended_tx, mut ended) = watch::channel(false);
    let (tx, rx) = mpsc::channel(16);
    peer.send(Request::Events {
        after: 0,
        follow: true,
    })
    .await?;
    let following = Following {
        term: term.clone(),
        view: view.clone(),
        left: left.clone(),
    };
    let follow = tokio::spawn(following.run(peer, rx, ended_tx));
    if let Drawing::Lines(Some(note)) = &drawing {
        term.lock().unwrap().notice(Level::Warning, note);
    }
    let prompt = Prompt::open(&term, Some(history), drawing == Drawing::Pane)?;
    prompt.commands(OWN_WORDS.iter().map(|w| (*w).to_owned()).collect());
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
                if !view.lock().unwrap().running() {
                    continue;
                }
                term.lock()
                    .unwrap()
                    .notice(Level::Info, "Stopping the turn.");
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

/// The stream, shown as it goes by.
struct Following {
    term: Arc<Mutex<Term>>,
    view: Arc<Mutex<View>>,
    /// The human has left: the end of the stream is no news.
    left: Arc<AtomicBool>,
}

impl Following {
    /// Show what `peer` sends and send it what the prompt asks (`requests`,
    /// each with the line typed for it, if it is input), until the session
    /// ends or the prompt is done (`requests` closed); `ended` says the
    /// session ended.
    async fn run(
        self,
        mut peer: UnixPeer,
        mut requests: mpsc::Receiver<(Request, Option<String>)>,
        ended: watch::Sender<bool>,
    ) {
        // Whether the session ended (else the human left).
        let session_ended = loop {
            tokio::select! {
                frame = peer.recv() => match frame {
                    None => break true,
                    Some(Ok(frame)) => self.show(&frame),
                    Some(Err(TransportError::NotAFrame(_))) => {}
                    Some(Err(e)) => {
                        self.say(Level::Error, &report(&e));
                        break true;
                    }
                },
                request = requests.recv() => match request {
                    Some((request, typed)) => {
                        let Ok(id) = peer.send(request).await else {
                            break true;
                        };
                        if let Some(line) = typed {
                            self.term.lock().unwrap().sent(id, line);
                        }
                    }
                    None => break false,
                },
            }
        };
        // The stream may stop in the middle of an answer: what is held of it
        // is drawn.
        self.term.lock().unwrap().ended();
        if !session_ended {
            return;
        }
        ended.send_replace(true);
        if !self.left.load(Ordering::Relaxed) {
            let text = "The background session has ended: press Enter to leave.";
            self.say(Level::Warning, text);
        }
    }

    /// One frame, as [`View::frame`] says. A reply ends the wait for the
    /// line its request sent ([`Renderer::replied`]).
    fn show(&self, frame: &Frame) {
        if let Body::Wire(Outbound::Reply { id, .. }) = &frame.body {
            self.term.lock().unwrap().replied(id);
        }
        let shown = self.view.lock().unwrap().frame(frame);
        match shown {
            Shown::Frame => self.term.lock().unwrap().frame(frame, Instant::now()),
            Shown::FrameThen(level, text) => {
                self.term.lock().unwrap().frame(frame, Instant::now());
                self.say(level, &text);
            }
            Shown::Line(level, text) => self.say(level, &text),
            Shown::Nothing => {}
        }
    }

    fn say(&self, level: Level, text: &str) {
        self.term.lock().unwrap().notice(level, text);
    }
}
