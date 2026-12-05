//! The conversation's stream, opened before the conversation is built: the
//! terminal that shows it and the theme it draws in, who answers approval
//! asks, and a run that ends before its session starts.

use std::{process::ExitCode, sync::Arc};

use haest::{
    config::{Loaded, Spinner, TermStatus},
    runtime::Ui,
    session::{Hub, HubOptions, SessionPrompter},
};
use tokio::task::JoinHandle;

use crate::{
    args::Cli,
    ask, fail,
    mods::{CliPrompter, TermPrompter},
    palette,
    place::Place,
    render::{Renderer, TerminalOptions},
    term::{self, TermUi},
};

/// The conversation's stream, opened first: what the build says is in it,
/// and the terminal shows it (over stdio, the parent reads it from the
/// start; in the background, the log has it).
pub(super) struct Stream {
    pub(super) hub: Hub,
    pub(super) ui: Arc<TermUi>,
    /// The terminal showing it; None over stdio.
    pub(super) shown: Option<JoinHandle<()>>,
}

impl Stream {
    /// The stream, with `loaded`'s notes said in it. A background session's
    /// id is the one it was started under (`daemon`), whose socket the
    /// starter waits for. Where haest draws in color, it draws in the
    /// `theme` setting's palette from here on, and says when it cannot.
    pub(super) fn open(cli: &Cli, loaded: &Loaded, daemon: Option<String>, stdio: bool) -> Self {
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
        let shown = (!stdio).then(|| term::show(&ui));
        let theme = theme.flatten();
        loaded.notes.iter().chain(&theme).for_each(|n| ui.warn(n));
        Self { hub, ui, shown }
    }

    /// Who answers approval asks: over stdio or in the background
    /// (`alone`), the session's peers; at a terminal, the terminal, and the
    /// peers as well when they may answer (`peers`).
    pub(super) fn prompter(&self, alone: bool, json: bool, peers: bool) -> CliPrompter {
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
    pub(super) async fn ended(self, code: u8, why: impl std::fmt::Display) -> ExitCode {
        self.hub.close();
        if let Some(shown) = self.shown {
            let _ = shown.await;
        }
        fail(code, why)
    }
}
