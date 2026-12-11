//! `haest attach`: a background session in this terminal, over its control
//! socket. It opens on the conversation so far and how it stands (the
//! first frame, [`first`]: its history, then what the stream's ring holds,
//! a turn that runs from its start), then its stream shows as it goes by;
//! a line typed goes to it as a person's input, slash commands included
//! (the session resolves them, `daemon/slash.rs`), a `y` too; an approval
//! it asks is asked as one process asks it: the prompt gives way to it (its
//! line kept), and the answer is read as its question's own
//! (`follow.rs`, PLAN D94). Ctrl+C before the first frame gives the attach
//! up (nothing is attached yet that it could stop); after it, Ctrl+C stops
//! the turn that runs, at the prompt or at an approval's question, never a
//! /compact (shown as it runs; whether an interrupt stops one depends on
//! the session's host, which the wire does not say: PLAN G17); a second in
//! the same turn leaves it running, as one process quits there. Ctrl+D or
//! /detach leaves it running, /stop ends it. Several terminals
//! may attach to one session, each seeing the others' input. An answer's
//! ANVIL blocks are drawn and never asked here: it says so, and a reply
//! goes in the human's words.

mod first;
mod follow;
mod pressed;
mod reading;
mod view;

use std::{
    collections::HashMap,
    path::Path,
    process::ExitCode,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

use haest::{
    config::{Config, Loaded},
    core::error::report,
    session::Body,
    transport::{UnixPeer, connect_session, running_sessions},
    wire::{Access, Level, Outbound, Request},
};
use tokio::{
    signal::unix::{Signal, SignalKind, signal},
    sync::{mpsc, watch},
};
use tokio_util::sync::CancellationToken;

use self::{
    follow::{Following, Unread},
    reading::Reading,
    view::View,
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

/// The commands this prompt takes itself, for Tab in the pane (the session
/// resolves the rest).
const OWN_WORDS: [&str; 4] = ["detach", "expand", "help", "stop"];

/// What is said when Ctrl+C gives the attach up before its first frame.
const NOT_ATTACHED: &str = "not attached: Ctrl+C before the session's first frame";

/// How an attach ends.
enum Left {
    /// The human left, or the session ended: what to say.
    Said(String),
    /// Ctrl+C before the first frame was drawn: nothing was attached.
    CtrlC,
}

pub(crate) async fn run(id: Option<&str>, loaded: &Loaded) -> ExitCode {
    let dir = loaded.config.control_dir();
    let history = loaded.config.settings.data_dir.join("history");
    // The terminal attached is interactive: the pane if the setting says so.
    let drawing = tui::choose(loaded.config.ui, false, None, tui::terminal());
    // Ctrl+C is haest's from here, before the prompt first opens (a
    // read puts back the handler it found, so ours must be in place
    // first). Until the first frame is drawn it gives the attach up
    // ([`before_ctrl_c`]), wherever the wait for that frame is: the
    // pick, the dial, the terminal's colour query, the snapshot, the
    // stream. Then it is the session's (`Pressed`). Failing to take it
    // fails the attach outright: the hold below must never stand
    // without it, or a signal would end haest with ECHO held off.
    let mut ctrl_c = match signal(SignalKind::interrupt()) {
        Ok(ctrl_c) => ctrl_c,
        Err(why) => {
            errln!("haest: {}", inert(&report(&why)));
            return ExitCode::FAILURE;
        }
    };
    // Keys typed from here until the first frame is drawn wait unheard:
    // ECHO held off, line mode only (the pane is raw already, and the
    // modes it saves as the terminal's own must stay the terminal's), so
    // the terminal does not echo them above that frame; their bytes are
    // read after the hold. ISIG stays on: Ctrl+C is the signal that gives
    // the attach up, and Ctrl+\ ends haest with the modes put back
    // (`signals.rs`). Ctrl+Z is off meanwhile, a byte the prompt reads
    // after the hold, so the shell never takes back a terminal with its
    // ECHO held off. `attached` drops the hold where the wait for that
    // frame ends, before the first read.
    let unheard = matches!(drawing, Drawing::Lines(_)).then(|| {
        modes::Changed::on(libc::STDIN_FILENO, |m| {
            m.c_lflag &= !libc::ECHO;
            m.c_cc[libc::VSUSP] = libc::_POSIX_VDISABLE;
        })
    });
    let done = match before_ctrl_c(&mut ctrl_c, pick(&dir, id)).await {
        None => Ok(Left::CtrlC),
        Some(Ok(peer)) if peer.access() != Access::Command => Err(format!(
            "that session may only be watched: haest ctl events {} --follow",
            short(&peer.hello().sid)
        )),
        Some(Ok(peer)) => attached(peer, &history, &loaded.config, drawing, unheard, ctrl_c)
            .await
            .map_err(|e| report(&*e)),
        Some(Err(why)) => Err(why),
    };
    match done {
        Ok(Left::Said(said)) => {
            errln!("{}", inert(&said));
            ExitCode::SUCCESS
        }
        Ok(Left::CtrlC) => {
            errln!("haest: {NOT_ATTACHED}");
            ExitCode::from(130)
        }
        Err(why) => {
            errln!("haest: {}", inert(&why));
            ExitCode::FAILURE
        }
    }
}

/// `wait`'s outcome, or None when Ctrl+C comes first: the attach is given
/// up. `wait` wins a tie, so a first frame drawn as Ctrl+C comes leaves
/// that Ctrl+C to the session ([`Pressed`](pressed::Pressed)).
async fn before_ctrl_c<T>(ctrl_c: &mut Signal, wait: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        done = wait => Some(done),
        _ = ctrl_c.recv() => None,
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

/// The terminal attached to `peer` until the human leaves or the session
/// ends; markdown and the theme as `config` says, and drawn as `drawing`
/// says: in the TUI's pane or as lines (with why, at a terminal that
/// cannot show the pane `ui = "tui"` asked for). Paths are named from
/// where this terminal is. `unheard`, the keys held for the first frame;
/// `ctrl_c` gives the attach up until that frame is drawn.
async fn attached(
    mut peer: UnixPeer,
    history: &Path,
    config: &Config,
    drawing: Drawing,
    unheard: Option<modes::Changed>,
    mut ctrl_c: Signal,
) -> anyhow::Result<Left> {
    let sid = short(&peer.hello().sid).to_string();
    let session = match &peer.hello().body {
        Body::Wire(Outbound::Hello(hello)) => hello.session.clone(),
        _ => String::new(),
    };
    let term = Arc::new(Mutex::new(terminal(config)));
    // Asked before anything else is: the snapshot's call reads up to its
    // reply, and would drop another's that came first.
    let Some(first) = before_ctrl_c(&mut ctrl_c, first::ask(&mut peer)).await else {
        return Ok(Left::CtrlC);
    };
    let first = first?;
    // Its reply names the ANVIL kinds the session asks (it waits for a
    // running turn to end).
    let inventory_request = peer.send(Request::Inventory).await?;
    let view = Arc::new(Mutex::new(View::new(inventory_request)));
    let left = Arc::new(AtomicBool::new(false));
    let (ended_tx, ended) = watch::channel(false);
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
    // The keys typed since `run` began wait unheard for the first
    // frame, so a line is read below the history it was typed against,
    // never above it (line mode; the pane is raw and reads its own
    // keys into its composer from the start). The session's end ends
    // the wait too (the frame is drawn as far as it came), and
    // ANSWER_WAIT bounds it, as it bounds an unanswered snapshot.
    if let Some(hold) = unheard {
        let shown = tokio::time::timeout(ANSWER_WAIT, first_shown.wait_for(|shown| *shown));
        if before_ctrl_c(&mut ctrl_c, shown).await.is_none() {
            follow.abort();
            prompt.close().await;
            return Ok(Left::CtrlC);
        }
        drop(hold);
    }
    let reading = Reading {
        prompt: &prompt,
        term,
        view,
        reader,
        detaching,
        unread,
        left,
        requests: tx,
        ended,
        sid,
        session,
    };
    let said = reading.run(ctrl_c, follow).await?;
    prompt.save(history);
    prompt.close().await;
    Ok(Left::Said(said))
}

/// Where the session is drawn: markdown as `config` says, no spinner (the
/// prompt stays open while turns run, and holds the last row), paths
/// named from where this terminal is, and the theme's colors where haest
/// draws in color (`install` queries the terminal only where stderr is
/// the one drawn on).
fn terminal(config: &Config) -> Term {
    let opts = TerminalOptions {
        markdown: config.markdown,
        ..TerminalOptions::default()
    };
    let place = Place::of(config.settings.cwd.clone(), &config.settings.home);
    let mut term = Renderer::terminal(opts).watching().at_place(place);
    if term.draws_color()
        && let Some(note) = palette::install(&config.theme, &config.settings)
    {
        term.notice(Level::Warning, &note);
    }
    term
}
