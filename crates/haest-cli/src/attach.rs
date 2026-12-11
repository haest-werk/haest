//! `haest attach`: a background session in this terminal, over its control
//! socket. It opens on the conversation so far and how it stands (the
//! first frame, [`first`]: its history, then what the stream's ring holds,
//! a turn that runs from its start), then its stream shows as it goes by;
//! a line typed goes to it as a person's input, slash commands included
//! (the session resolves them, `daemon/slash.rs`), a `y` too; an approval
//! it asks is asked as one process asks it: the prompt gives way to it (its
//! line kept), and the answer is read as its question's own
//! (`follow.rs`, PLAN D94). Ctrl+C stops the turn that runs, at the
//! prompt or at an approval's question, never a /compact (shown as it
//! runs; whether an interrupt stops one depends on the session's host,
//! which the wire does not say: PLAN G17); a second in the same turn
//! leaves it running, as one process quits there. Ctrl+D or /detach leaves
//! it running, /stop ends it. Several terminals
//! may attach to one session, each seeing the others' input. An answer's
//! ANVIL blocks are drawn and never asked here: it says so, and a reply
//! goes in the human's words.

mod first;
mod follow;
mod view;

use std::{
    collections::HashMap,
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
use tokio::{
    signal::unix::{Signal, SignalKind, signal},
    sync::{mpsc, watch},
};
use tokio_util::sync::CancellationToken;

use self::{
    follow::{Following, Unread},
    view::{CtrlC, Line, View},
};
use crate::{
    ctl::{ANSWER_WAIT, connect},
    modes, palette,
    place::Place,
    prompt::Prompt,
    render::{Renderer, TerminalOptions, inert},
    say::errln,
    short,
    term::{Reader, Term},
    tui::{self, Drawing},
};

/// How long /stop waits for the session to end.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// The commands this prompt takes itself, for Tab in the pane (the session
/// resolves the rest).
const OWN_WORDS: [&str; 4] = ["detach", "expand", "help", "stop"];

/// What this prompt takes; the session's own commands follow (`/help`).
const HELP: &str = "Here: Ctrl+D or /detach leaves the session running, /stop ends it, Ctrl+C stops the turn that runs (a second in it detaches), an approval is asked as its own question (y / a / N), /expand (Ctrl+O in the TUI) shows the last tool output cut short, whole. The session's commands:";

pub(crate) async fn run(id: Option<&str>, loaded: &Loaded) -> ExitCode {
    let dir = loaded.config.control_dir();
    let history = loaded.config.settings.data_dir.join("history");
    // The terminal attached is interactive: the pane if the setting says so.
    let drawing = tui::choose(loaded.config.ui, false, None, tui::terminal());
    // Ctrl+C is haest's from here, before the prompt first opens (a
    // read puts back the handler it found, so ours must be in place
    // first): a signal during the waits below is buffered by the
    // stream until `Pressed` (spawned in `attached`) polls it, asking
    // nothing while no turn runs, and stopping a turn that has
    // started by then; a Ctrl+C key pressed meanwhile is a byte the
    // prompt reads after the hold (ISIG held off below). Left to the
    // terminal a signal would kill haest during the snapshot wait,
    // ECHO held off. Failing to take it fails the attach outright:
    // the hold below it must never stand without it.
    let ctrl_c = match signal(SignalKind::interrupt()) {
        Ok(ctrl_c) => ctrl_c,
        Err(why) => {
            errln!("haest: {}", inert(&report(&why)));
            return ExitCode::FAILURE;
        }
    };
    // Keys typed from here until the first frame is drawn wait unheard:
    // ECHO and ISIG held off, line mode only (the pane is raw already,
    // and the modes it saves as the terminal's own must stay the
    // terminal's), so the terminal neither echoes them nor stops on
    // Ctrl+Z meanwhile; their bytes read after the hold, a Ctrl+C
    // among them as the prompt's own. `attached` drops the hold where
    // the wait for that frame ends, before the first read.
    let unheard = matches!(drawing, Drawing::Lines(_)).then(|| {
        modes::Changed::on(libc::STDIN_FILENO, |m| {
            m.c_lflag &= !(libc::ECHO | libc::ISIG);
        })
    });
    let done = match pick(&dir, id).await {
        Ok(peer) if peer.access() != Access::Command => Err(format!(
            "that session may only be watched: haest ctl events {} --follow",
            short(&peer.hello().sid)
        )),
        Ok(peer) => attached(peer, &history, &loaded.config, drawing, unheard, ctrl_c)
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
    unheard: Option<modes::Changed>,
    ctrl_c: Signal,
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
    let first = first::ask(&mut peer).await?;
    // Its reply names the ANVIL kinds the session asks (it waits for a
    // running turn to end).
    let inventory_request = peer.send(Request::Inventory).await?;
    let view = Arc::new(Mutex::new(View::new(inventory_request)));
    let left = Arc::new(AtomicBool::new(false));
    let (ended_tx, mut ended) = watch::channel(false);
    let (first_shown_tx, mut first_shown) = watch::channel(false);
    let (tx, rx) = mpsc::channel(16);
    let (answers, answered) = mpsc::unbounded_channel();
    if let Drawing::Lines(Some(note)) = &drawing {
        term.lock().unwrap().notice(Level::Warning, note);
    }
    // The prompt opens before the stream is followed: the pane's start
    // holds the terminal raw while it asks the terminal about itself, and
    // a line drawn meanwhile loses its carriage returns.
    let prompt = Prompt::open(&term, Some(history), drawing == Drawing::Pane, None)?;
    prompt.commands(OWN_WORDS.iter().map(|w| (*w).to_owned()).collect());
    let reader = Arc::new(Reader::default());
    // A second Ctrl+C in a turn, as the signal: the approval questions
    // asked here give up the terminal, and the prompt gives way.
    let detaching = CancellationToken::new();
    let unread = Arc::new(Unread::default());
    let following = Following {
        term: term.clone(),
        view: view.clone(),
        left: left.clone(),
        first,
        first_shown: first_shown_tx,
        reader: reader.clone(),
        answers,
        asking: HashMap::new(),
        detaching: detaching.clone(),
        unread: unread.clone(),
    };
    let follow = tokio::spawn(following.run(peer, rx, answered, ended_tx));
    let pressed = Pressed {
        term: term.clone(),
        view: view.clone(),
        requests: tx.clone(),
        detaching: detaching.clone(),
    };
    let interrupts = tokio::spawn(pressed.on(ctrl_c));
    let detached = format!(
        "Detached from {sid}: it goes on. haest attach {sid} comes back to it, haest ctl stop {sid} ends it."
    );
    let ended_text = "The background session has ended.".to_string();
    // The keys typed since `run` began wait unheard for the first
    // frame, so a line is read below the history it was typed against,
    // never above it (line mode; the pane is raw and reads its own
    // keys into its composer from the start). ANSWER_WAIT bounds the
    // wait, as it bounds an unanswered snapshot: a session answering
    // neither holds the terminal up to twice that long, and its
    // Ctrl+C asks nothing before the first frame says a turn runs.
    if let Some(hold) = unheard {
        let _ = tokio::time::timeout(ANSWER_WAIT, first_shown.wait_for(|shown| *shown)).await;
        drop(hold);
    }
    let said = loop {
        if *ended.borrow() {
            break ended_text;
        }
        // A line this terminal sent and the session gave back unread (the
        // human stopped first) is where they type again, in front of it.
        for (sent, line) in unread.take() {
            prompt.give_back(sent, &line);
        }
        // An approval asked meanwhile takes the terminal: the prompt gives
        // way to it, and opens again after it on the line as it stood. So
        // does a detach asked by the signal, and a line given back.
        term.lock().unwrap().set_wakes(prompt.gives_way());
        let gives_way = async {
            tokio::select! {
                () = reader.wanted() => {}
                () = detaching.cancelled() => {}
                () = unread.came() => {}
            }
        };
        let read = prompt
            .read_until(&term, reader.stdin(), gives_way, || {})
            .await?;
        if detaching.is_cancelled() {
            break detached;
        }
        let Some(line) = read else {
            continue;
        };
        if *ended.borrow() {
            break ended_text;
        }
        // With the line typed, for input this terminal does not write again.
        let request = match line {
            Ok(text) if text.trim().is_empty() => continue,
            Ok(text) => {
                prompt.remember(&text);
                match View::line(&text) {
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
                    Line::Send(text) => (Request::turn(text.clone()), Some(text)),
                }
            }
            Err(ReadlineError::Interrupted) => match pressed_ctrl_c(&term, &view) {
                CtrlC::Stop => (Request::Control(Control::Interrupt), None),
                CtrlC::Detach => break detached,
                CtrlC::Nothing => continue,
            },
            Err(ReadlineError::Eof) => break detached,
            Err(e) => return Err(e.into()),
        };
        if tx.send(request).await.is_err() {
            break ended_text;
        }
    };
    left.store(true, Ordering::Relaxed);
    // The follow ends with its requests, and the connection with it.
    interrupts.abort();
    drop(tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), follow).await;
    prompt.save(history);
    prompt.close().await;
    Ok(said)
}

/// What a first Ctrl+C in a turn says the second does: one process says
/// it quits ([`QUIT`](crate::render::QUIT)).
const DETACH_KEY: &str = "Ctrl+C again to detach";

/// Ctrl+C, as [`View::ctrl_c`] takes it: a stop of the turn that runs is
/// said here, with what a second Ctrl+C in it does.
fn pressed_ctrl_c(term: &Mutex<Term>, view: &Mutex<View>) -> CtrlC {
    let pressed = view.lock().unwrap().ctrl_c();
    if pressed == CtrlC::Stop {
        let said = format!("Stopping the turn... ({DETACH_KEY})");
        term.lock().unwrap().notice(Level::Warning, &said);
    }
    pressed
}

/// Ctrl+C as the signal: at an approval's question, read with the terminal
/// not raw, or in the pane while a question waits. It does what Ctrl+C at
/// the prompt does ([`pressed_ctrl_c`]), and never ends haest the default
/// way.
struct Pressed {
    term: Arc<Mutex<Term>>,
    view: Arc<Mutex<View>>,
    /// Where a stop goes, for the session.
    requests: mpsc::Sender<(Request, Option<String>)>,
    /// Cancelled for a detach: the questions asked here give up the
    /// terminal, and the prompt gives way and leaves.
    detaching: CancellationToken,
}

impl Pressed {
    /// Takes each `ctrl_c` until the requests close, a detach, or the
    /// attach ends (aborted as it does).
    async fn on(self, mut ctrl_c: Signal) {
        while ctrl_c.recv().await.is_some() {
            match pressed_ctrl_c(&self.term, &self.view) {
                CtrlC::Stop => {
                    let stop = (Request::Control(Control::Interrupt), None);
                    if self.requests.send(stop).await.is_err() {
                        return;
                    }
                }
                CtrlC::Detach => {
                    self.detaching.cancel();
                    return;
                }
                CtrlC::Nothing => {}
            }
        }
    }
}
