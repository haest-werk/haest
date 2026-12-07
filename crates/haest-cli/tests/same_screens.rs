//! PLAN D94's test, the two-process side that exists today: one scripted
//! scenario run twice with the same keys, once in one process (`haest` at
//! the terminal, as tests/tui.rs runs it) and once in two (`haest --bg`,
//! then `haest attach` at the terminal, D71), and the screens compared, in
//! lines and in the pane. Jonas, 2026-12-07: "run haest cli/tui connected
//! over ... some transport or IPC to backend.. should work EXACTLY the
//! same".
//!
//! The screens are compared cell by cell, each cell's text and look (its
//! colors, bold, dim, italic, underline, inverse), and where the cursor
//! is. One process runs first; the attached screen is then waited for
//! until it is one process's, so a frame it draws later is no difference,
//! and one it never draws fails with where the two differ.
//!
//! Red is the point. A case whose two screens differ today is the same
//! assertion under `#[ignore = "<why>"]`, naming the known difference (PLAN
//! G17's item) or `NEW: <what>` for one G17 does not list, so the suite
//! stays green and `cargo test --test same_screens -- --ignored` lists
//! what is still red. Only what changes from run to run is masked
//! (`support::two_ways::screen::masks`).
//!
//! Not driven: G17 (7)'s approval wait. With `timeouts` at its default, one
//! process denies an unanswered approval after `ask`'s 10 minutes, and a
//! background session waits for ever (D71); any `timeouts` a test sets
//! holds in both, so the difference shows only past 10 minutes, beyond what
//! a test run may take.

#![cfg(feature = "daemon")]

#[path = "same_screens/asks.rs"]
mod asks;
#[path = "same_screens/masks.rs"]
mod masks;
#[path = "same_screens/starts.rs"]
mod starts;
#[path = "same_screens/stops.rs"]
mod stops;
mod support;
#[path = "same_screens/turns.rs"]
mod turns;

use support::two_ways::{
    Run, Setup, Ui, Way,
    screen::{Screen, from_the_first_line_typed},
};

/// `drive` run on `setup`, drawn as `ui` says, in one process and then
/// attached; the attached screen waited for until it is one process's
/// ([`Run::comes_to`]), each [`Run::steady`] and `cut`.
fn compared(
    name: &str,
    ui: Ui,
    setup: &Setup,
    cut: fn(Screen) -> Screen,
    drive: impl Fn(&mut Run),
) {
    let reference = {
        let mut run = Run::start(name, Way::OneProcess, ui, setup);
        drive(&mut run);
        cut(run.steady())
    };
    let mut run = Run::start(name, Way::Attached, ui, setup);
    drive(&mut run);
    run.comes_to(&reference, cut);
}

/// [`compared`] from the first line typed on: what the keys did (how each
/// greets the terminal is a case of its own).
fn same_screens(name: &str, ui: Ui, setup: &Setup, drive: impl Fn(&mut Run)) {
    compared(name, ui, setup, from_the_first_line_typed, drive);
}

/// [`compared`] whole: how each greets the terminal.
fn same_whole_screens(name: &str, ui: Ui, setup: &Setup, drive: impl Fn(&mut Run)) {
    compared(name, ui, setup, |screen| screen, drive);
}

/// A case, a function of the `ui` it runs in, as two tests: `line` and
/// `tui`, each with its own attributes (`#[ignore = "..."]` where its two
/// screens differ today).
macro_rules! in_both_uis {
    ($case:ident, line $(#[$line:meta])*, tui $(#[$tui:meta])*) => {
        mod $case {
            use crate::support::two_ways::Ui;

            #[test]
            $(#[$line])*
            fn line() {
                super::$case(Ui::Line);
            }

            #[test]
            $(#[$tui])*
            fn tui() {
                super::$case(Ui::Tui);
            }
        }
    };
}
pub(crate) use in_both_uis;
