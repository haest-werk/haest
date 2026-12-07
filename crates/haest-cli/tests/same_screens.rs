//! PLAN D94's test, the two-process side that exists today: one scripted
//! scenario run twice with the same keys, once in one process (`haest` at
//! the terminal, as tests/tui.rs runs it) and once in two (`haest --bg`,
//! then `haest attach` at the terminal, D71), and the screens compared, in
//! lines and in the pane. Jonas, 2026-12-07: "run haest cli/tui connected
//! over ... some transport or IPC to backend.. should work EXACTLY the
//! same".
//!
//! Red is the point. A case whose two screens differ today is the same
//! assertion under `#[ignore = "<why>"]`, naming the known difference (PLAN
//! G17's item) or `NEW: <what>` for one G17 does not list, so the suite
//! stays green and `cargo test --test same_screens -- --ignored` lists
//! what is still red. Only what changes from run to run is masked
//! (`support::two_ways::screen::steady`).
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
    screen::{assert_same, from_the_first_line_typed},
};

/// `drive` run both ways on `setup`, drawn as `ui` says: what each leaves
/// on the screen, steady ([`Run::steady`]), one process's first.
fn both_ways(name: &str, ui: Ui, setup: &Setup, drive: impl Fn(&mut Run)) -> [String; 2] {
    [Way::OneProcess, Way::Attached].map(|way| {
        let mut run = Run::start(name, way, ui, setup);
        drive(&mut run);
        run.steady()
    })
}

/// [`both_ways`], the two screens the same from the first line typed on:
/// what the keys did (how each greets the terminal is a case of its own).
fn same_screens(name: &str, ui: Ui, setup: &Setup, drive: impl Fn(&mut Run)) {
    let [one, two] = both_ways(name, ui, setup, drive);
    assert_same(
        from_the_first_line_typed(&one),
        from_the_first_line_typed(&two),
    );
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
