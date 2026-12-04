//! The pane on the terminal: a task takes the renderer's handoffs, the
//! prompt's requests and the keys, in the order each came, and draws the
//! pane after each. A thread of its own reads the keys.

use std::{thread, time::Duration, time::Instant};

use crossterm::event::{self, Event, KeyEvent};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
    time::MissedTickBehavior,
};

use super::{
    app::{App, Request},
    handle::Handoff,
    keys::Act,
    restore,
    screen::Live,
};
use crate::render::SPIN_EVERY;

/// What the terminal sends; what was typed with when it was read.
pub(super) enum TermEvent {
    Key(KeyEvent, Instant),
    Paste(String, Instant),
    /// Its size changed: the pane is drawn again, and follows it (the
    /// screen is read before every write, `inline.rs`).
    Resize,
    /// It is gone (its window closed, the other end of a pty let go), or
    /// can no longer be read: the last thing it sends.
    Lost,
}

/// What the terminal sends, read on a thread of its own until `tx` closes
/// or the terminal is lost. Its reads always end within 100 ms (crossterm's
/// `use-dev-tty` reader, Cargo.toml), so a terminal that hung up is seen
/// within that, never read in a loop for ever.
pub(super) fn read_terminal(tx: UnboundedSender<TermEvent>) {
    thread::spawn(move || {
        while !tx.is_closed() {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => {}
                Ok(false) if !hung_up() => continue,
                Ok(false) | Err(_) => break,
            }
            let sent = match event::read() {
                Ok(Event::Key(key)) => TermEvent::Key(key, Instant::now()),
                Ok(Event::Paste(text)) => TermEvent::Paste(text, Instant::now()),
                Ok(Event::Resize(..)) => TermEvent::Resize,
                Ok(_) => continue,
                Err(_) => break,
            };
            if tx.send(sent).is_err() {
                return;
            }
        }
        let _ = tx.send(TermEvent::Lost);
    });
}

/// The terminal the keys come from (stdin: the pane runs only when it is
/// one) hung up. poll(2) says so at once; a read only ever gives nothing.
fn hung_up() -> bool {
    let mut stdin = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    #[expect(unsafe_code, reason = "poll(2): whether the terminal hung up")]
    // SAFETY: one valid, initialised pollfd, and the count says one.
    let ready = unsafe { libc::poll(&raw mut stdin, 1, 0) };
    ready > 0 && stdin.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
}

/// The pane, until the prompt is done with it (`requests` closed), haest
/// exits ([`Handoff::Leave`]) or the terminal is lost: then it leaves the
/// screen, and the terminal is as haest found it. What the renderer handed
/// over after that is handed back, to be written as lines.
pub(super) async fn run(
    mut app: App<Live>,
    mut handoffs: UnboundedReceiver<Handoff>,
    mut requests: UnboundedReceiver<Request>,
    mut events: UnboundedReceiver<TermEvent>,
) -> UnboundedReceiver<Handoff> {
    let mut ticks = tokio::time::interval(SPIN_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut went = draw(&mut app);
    let lost = loop {
        // A write that failed ends the pane; when the terminal hung up,
        // that was the first sign of it (the status row draws every tick).
        if went.is_err() {
            break hung_up();
        }
        tokio::select! {
            handoff = handoffs.recv() => {
                let Some(handoff) = handoff else { break false };
                went = step(&mut app, |app| {
                    app.receive(handoff)?;
                    while let Ok(handoff) = handoffs.try_recv() {
                        app.receive(handoff)?;
                    }
                    Ok(())
                });
                if app.leaving() {
                    break false;
                }
            }
            request = requests.recv() => {
                let Some(request) = request else { break false };
                went = step(&mut app, |app| app.request(request));
            }
            event = events.recv() => {
                let event = match event {
                    Some(TermEvent::Lost) | None => break true,
                    Some(event) => event,
                };
                let mut act = Act::Nothing;
                went = step(&mut app, |app| match event {
                    TermEvent::Key(key, at) => {
                        act = app.key(key, at)?;
                        Ok(())
                    }
                    TermEvent::Paste(text, at) => {
                        app.paste(&text, at);
                        Ok(())
                    }
                    TermEvent::Resize | TermEvent::Lost => Ok(()),
                });
                match act {
                    Act::Interrupt => interrupt(),
                    // Not under the write lock: the restore takes it.
                    Act::Stop if went.is_ok() => went = stop(&mut app),
                    Act::Stop | Act::Nothing => {}
                }
            }
            _ = ticks.tick(), if app.ticking() => went = draw(&mut app),
        }
    };
    if lost && app.lost() == Act::Interrupt {
        interrupt();
    }
    if let Ok(_writing) = restore::writing() {
        // What came before the prompt was done is in the transcript.
        let _ = app.leave(&mut handoffs);
    }
    restore::now();
    app.left();
    handoffs
}

/// `change` to the app, then the pane drawn, shown at once.
fn step(
    app: &mut App<Live>,
    change: impl FnOnce(&mut App<Live>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _writing = restore::writing()?;
    app.inline.sync(true)?;
    change(app)?;
    paint(app)?;
    app.inline.sync(false)
}

fn draw(app: &mut App<Live>) -> std::io::Result<()> {
    let _writing = restore::writing()?;
    app.inline.sync(true)?;
    paint(app)?;
    app.inline.sync(false)
}

fn paint(app: &mut App<Live>) -> std::io::Result<()> {
    app.draw(Instant::now())?;
    restore::set_top(app.inline.area().y);
    Ok(())
}

/// Ctrl+Z: the pane leaves the screen and haest stops, as Ctrl+Z stops it
/// in line mode; once it goes on, the pane is drawn again from the
/// cursor's row, under what the shell wrote meanwhile.
fn stop(app: &mut App<Live>) -> std::io::Result<()> {
    restore::stop()?;
    {
        let _writing = restore::writing()?;
        app.inline.restart()?;
    }
    draw(app)
}

/// Ctrl+C as the terminal sends it in line mode: this process gets SIGINT,
/// and whatever waits for it (`run.rs`) acts.
fn interrupt() {
    #[expect(
        unsafe_code,
        reason = "raise(3): the SIGINT the terminal sends in line mode"
    )]
    // SAFETY: no memory is passed. SIGINT has a handler (tokio's, installed
    // before the pane started), so it does not end the process here.
    unsafe {
        libc::raise(libc::SIGINT);
    }
}
