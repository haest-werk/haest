//! The broker link `broker_url` names: a fleet view elsewhere watches the
//! conversation through it (or drives it, with `broker_access = command`),
//! its input another program's.

use std::{sync::Arc, time::Duration};

use haest::{
    config::{BrokerAccess, Keys, Loaded},
    core::error::report,
    runtime::Ui,
    transport::{Broker, Ended, Grant},
    wire::Origin,
};
use tokio::task::JoinHandle;

use crate::{run::Session, term::TermUi};

/// How long a closing run waits for the link to hand over the last frames.
const DRAIN: Duration = Duration::from_secs(2);

/// The link `broker_url` names, as a run starts.
pub(crate) struct BrokerLink {
    url: String,
    access: BrokerAccess,
    /// Where `HAEST_BROKER_TOKEN` is read from once the link is dialed.
    keys: Keys,
}

impl BrokerLink {
    /// The link `loaded` names; None with no `broker_url`. Its token is
    /// read only when it is dialed ([`attach`](Self::attach)), so its
    /// command (a vault that may ask for a touch) runs only for a
    /// conversation that is up.
    pub(crate) fn of(loaded: &Loaded) -> Option<Self> {
        let url = loaded.config.broker_url.clone()?;
        if url.trim().is_empty() {
            return None;
        }
        Some(Self {
            url,
            access: loaded.config.broker_access,
            keys: loaded.keys.clone(),
        })
    }

    /// Whether a peer on the link may answer approval asks: it gives
    /// `command` access. The terminal is asked as well, so a link whose
    /// token then cannot be read leaves the asks with the terminal.
    pub(crate) fn answers_asks(&self) -> bool {
        matches!(self.access, BrokerAccess::Command)
    }

    /// Reads the token and dials the link for `session`. A broker that
    /// refuses the token is said and not dialed again; a URL that is not
    /// one, or a token whose command failed, is said, and the run goes on
    /// without the link (never dialed without the token that was meant). It
    /// ends when the conversation does.
    ///
    /// The "Broker link" line is said once the link is set up, and the dial
    /// already runs on a task of its own then: a broker may have its
    /// catch-up answered before the line is in the stream. A broker that
    /// follows the stream gets the line either way, in the catch-up or
    /// after it.
    pub(crate) fn attach(self, session: &Session, ui: &Arc<TermUi>) -> Option<JoinHandle<()>> {
        let token = match haest::core::__private::read_key(&self.keys, "HAEST_BROKER_TOKEN") {
            Ok(token) => token,
            Err(why) => {
                ui.warn(&format!("No broker link: {why}"));
                return None;
            }
        };
        let grant = match self.access {
            BrokerAccess::Command => Grant::command(Origin::Agent),
            // Watch, and a level this command does not know yet: the least access.
            _ => Grant::watch(Origin::Agent),
        };
        // Said without its credentials: the URL is not where a secret goes,
        // but one may be there.
        let shown = haest::http::redacted_url(&self.url).into_owned();
        let mut link = Broker::new(self.url);
        if let Some(token) = token {
            link = link.with_token(token);
        }
        match link.attach(session.clone(), grant) {
            Ok(attached) => {
                ui.info(&format!("Broker link: {shown} ({})", self.access));
                let ui = ui.clone();
                Some(tokio::spawn(async move {
                    if let Ended::Failed(e) = attached.ended().await {
                        ui.warn(&format!("{}; haest no longer dials it.", report(&e)));
                    }
                }))
            }
            Err(e) => {
                ui.warn(&format!("No broker link: {}", report(&e)));
                None
            }
        }
    }
}

/// The link hands the broker the last frames, then ends; a broker that does
/// not read them is not waited for long.
pub(crate) async fn drain(link: Option<JoinHandle<()>>) {
    if let Some(mut link) = link
        && tokio::time::timeout(DRAIN, &mut link).await.is_err()
    {
        link.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(access: BrokerAccess) -> BrokerLink {
        BrokerLink {
            url: "ws://127.0.0.1:9/agents".into(),
            access,
            keys: Keys::new(),
        }
    }

    /// A peer on a link that only watches never answers an ask.
    #[test]
    fn a_link_answers_asks_only_with_command_access() {
        assert!(link(BrokerAccess::Command).answers_asks());
        assert!(!link(BrokerAccess::Watch).answers_asks());
    }
}
