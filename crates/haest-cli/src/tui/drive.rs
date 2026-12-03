//! The pane on the terminal: a task takes the renderer's pieces, the
//! prompt's requests and the keys, in the order each came, and draws the
//! pane after each. A thread of its own reads the keys.

use std::{thread, time::Duration, time::Instant};

use crossterm::event::{self, Event, KeyEvent};
use ratatui::layout::{Position, Size};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
    time::MissedTickBehavior,
};

use super::{
    app::{App, Request},
    feed::Piece,
    keys::Act,
    restore,
    screen::Live,
};
use crate::render::SPIN_EVERY;

/// What the terminal sends.
pub(super) enum Input {
    Key(KeyEvent),
    Paste(String),
    /// Its new size, and where its cursor is after it (a terminal that
    /// rewraps its lines moves it).
    Resize(Size, Option<Position>),
}

/// The keys, read on a thread of their own until `tx` closes. The cursor's
/// place is asked here too, right after a resize: the one reader of the
/// terminal asks, so nothing else holds it meanwhile.
pub(super) fn read_input(tx: UnboundedSender<Input>) {
    thread::spawn(move || {
        while !tx.is_closed() {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(_) => return,
            }
            let input = match event::read() {
                Ok(Event::Key(key)) => Input::Key(key),
                Ok(Event::Paste(text)) => Input::Paste(text),
                Ok(Event::Resize(width, height)) => {
                    let at = crossterm::cursor::position().ok();
                    Input::Resize(Size::new(width, height), at.map(Position::from))
                }
                Ok(_) => continue,
                Err(_) => return,
            };
            if tx.send(input).is_err() {
                return;
            }
        }
    });
}

/// The pane, until the prompt is done with it (`requests` closed): then it
/// leaves the screen, and the terminal is as haest found it. What the
/// renderer sent after that is handed back, to be written as lines.
pub(super) async fn run(
    mut app: App<Live>,
    mut pieces: UnboundedReceiver<Piece>,
    mut requests: UnboundedReceiver<Request>,
    mut input: UnboundedReceiver<Input>,
) -> UnboundedReceiver<Piece> {
    let mut ticks = tokio::time::interval(SPIN_EVERY);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut went = draw(&mut app);
    while went.is_ok() {
        tokio::select! {
            piece = pieces.recv() => {
                let Some(piece) = piece else { break };
                went = step(&mut app, |app| {
                    app.piece(piece)?;
                    while let Ok(piece) = pieces.try_recv() {
                        app.piece(piece)?;
                    }
                    Ok(())
                });
            }
            request = requests.recv() => {
                let Some(request) = request else { break };
                went = step(&mut app, |app| app.request(request));
            }
            typed = input.recv() => {
                let Some(typed) = typed else { break };
                went = step(&mut app, |app| match typed {
                    Input::Key(key) => {
                        if app.key(key)? == Act::Interrupt {
                            interrupt();
                        }
                        Ok(())
                    }
                    Input::Paste(text) => {
                        app.paste(&text);
                        Ok(())
                    }
                    Input::Resize(size, at) => app.resize(size, at),
                });
            }
            _ = ticks.tick(), if app.ticking() => went = draw(&mut app),
        }
    }
    if let Ok(_writing) = restore::writing() {
        // What came before the prompt was done is in the transcript.
        while let Ok(piece) = pieces.try_recv() {
            let _ = app.piece(piece);
        }
        let _ = app.answer_end();
        let _ = app.inline.leave();
    }
    restore::now();
    pieces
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
