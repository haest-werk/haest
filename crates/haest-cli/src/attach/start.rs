//! An attach up to its first frame: the session picked ([`pick`]), the
//! keys typed meanwhile held ([`hold_keys`], [`held_until_drawn`]), the
//! terminal set up ([`terminal`]), and Ctrl+C giving it all up
//! ([`before_ctrl_c`]).

use std::path::Path;

use haest::{
    config::Config,
    core::error::report,
    transport::{UnixPeer, connect_session, running_sessions},
    wire::Level,
};
use tokio::{signal::unix::Signal, sync::watch, task::JoinHandle};

use crate::{
    ctl::{ANSWER_WAIT, connect},
    modes, palette,
    place::Place,
    render::{Renderer, TerminalOptions},
    short,
    term::Term,
    tui::Drawing,
};

/// `wait`'s outcome, or None when Ctrl+C comes first: the attach is given
/// up. `wait` wins a tie, so a first frame drawn as Ctrl+C comes leaves
/// that Ctrl+C to the session ([`Pressed`](super::pressed::Pressed)).
pub(super) async fn before_ctrl_c<T>(
    ctrl_c: &mut Signal,
    wait: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        done = wait => Some(done),
        _ = ctrl_c.recv() => None,
    }
}

/// The session `id` names, else the one background session running here.
pub(super) async fn pick(dir: &Path, id: Option<&str>) -> Result<UnixPeer, String> {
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

/// Keys typed from now until the first frame is drawn wait unheard: ECHO
/// held off, line mode only (the pane is raw already, and the modes it
/// saves as the terminal's own must stay the terminal's), so the terminal
/// does not echo them above that frame; their bytes are read after the
/// hold. ISIG stays on: Ctrl+C is the signal that gives the attach up,
/// and Ctrl+\ ends haest with the modes put back (`signals.rs`). Ctrl+Z
/// is off meanwhile, a byte the prompt reads after the hold, so the shell
/// never takes back a terminal with its ECHO held off.
pub(super) fn hold_keys(drawing: &Drawing) -> Option<modes::Changed> {
    matches!(drawing, Drawing::Lines(_)).then(|| {
        modes::Changed::on(libc::STDIN_FILENO, |m| {
            m.c_lflag &= !libc::ECHO;
            m.c_cc[libc::VSUSP] = libc::_POSIX_VDISABLE;
        })
    })
}

/// The keys `unheard` holds, held until the first frame is drawn
/// (`shown`), so a line is read below the history it was typed against,
/// never above it. The session's end ends the wait too (the frame is
/// drawn as far as it came), and ANSWER_WAIT bounds it, as it bounds an
/// unanswered snapshot. False when Ctrl+C comes first: `follow` is
/// stopped then, and the attach is given up.
pub(super) async fn held_until_drawn(
    unheard: Option<modes::Changed>,
    shown: &mut watch::Receiver<bool>,
    ctrl_c: &mut Signal,
    follow: &JoinHandle<()>,
) -> bool {
    let Some(hold) = unheard else {
        return true;
    };
    let drawn = tokio::time::timeout(ANSWER_WAIT, shown.wait_for(|shown| *shown));
    if before_ctrl_c(ctrl_c, drawn).await.is_none() {
        follow.abort();
        return false;
    }
    drop(hold);
    true
}

/// Where the session is drawn: markdown as `config` says, no spinner (the
/// prompt stays open while turns run, and holds the last row), paths
/// named from where this terminal is, and the theme's colors where haest
/// draws in color (`install` queries the terminal only where stderr is
/// the one drawn on).
pub(super) fn terminal(config: &Config) -> Term {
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
