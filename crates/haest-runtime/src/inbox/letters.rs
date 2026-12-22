//! Texts in the inbox whose sender follows them ([`Letters`]): it learns
//! that a turn of main's read one, and can take one back until then. Every
//! other text is submitted and forgotten.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use haest_core::{AgentControl, SteerId, TurnInput};
use tokio::sync::oneshot;

/// How often a turn may leave one unread: a session runs such input a second
/// time, never a third.
const MAX_UNREAD: u8 = 2;

/// The followed texts no turn is done with, oldest first: shared by the
/// inbox's two ends and the turn that runs.
#[derive(Clone, Default)]
pub(crate) struct Letters(Arc<Mutex<Vec<Kept>>>);

struct Kept {
    from: String,
    text: String,
    at: At,
    /// How many turns that had it ended without reading it.
    unread: u8,
    /// What the turn that read it cost.
    read: oneshot::Sender<f64>,
}

/// Where one is.
enum At {
    /// In the inbox, held by its gate, or in a host's hands.
    Waiting,
    /// Queued for the running turn.
    Steered(AgentControl, SteerId),
    /// The running turn read it.
    Read,
    /// Its sender wants it back: whoever has it drops it.
    TakenBack,
}

impl Kept {
    /// Take it back; true when nobody has it any more.
    fn take_back(&mut self) -> bool {
        match &self.at {
            At::Read => false,
            At::Steered(control, id) if control.withdraw(*id).is_some() => true,
            _ => {
                self.at = At::TakenBack;
                false
            }
        }
    }
}

impl Letters {
    fn lock(&self) -> MutexGuard<'_, Vec<Kept>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where in `all` the oldest unread one is that `message` carries. haest
    /// may have put a line of its own ahead of it, or a note on a file after.
    fn find(all: &[Kept], message: &str) -> Option<usize> {
        all.iter()
            .position(|kept| !matches!(kept.at, At::Read) && message.contains(&kept.text))
    }

    /// Whether a turn is still to have `message`: false, once, for one its
    /// sender took back.
    pub(super) fn wanted(&self, message: &str) -> bool {
        let mut all = self.lock();
        let found = Self::find(&all, message).filter(|at| matches!(all[*at].at, At::TakenBack));
        found.map(|at| all.remove(at)).is_none()
    }

    /// `message` was queued for the running turn, as `id`.
    pub(super) fn steered(&self, message: &str, control: &AgentControl, id: SteerId) {
        let mut all = self.lock();
        if let Some(at) = Self::find(&all, message) {
            all[at].at = At::Steered(control.clone(), id);
        }
    }

    /// The turn that had `input` ended without reading it. One left unread
    /// too often is let go of: nobody will run it again.
    pub(crate) fn unread(&self, input: &TurnInput) {
        let mut all = self.lock();
        for part in input.parts() {
            if let Some(at) = Self::find(&all, part.text()) {
                all[at].unread += 1;
                if all[at].unread >= MAX_UNREAD {
                    all.remove(at);
                }
            }
        }
    }

    /// The running turn read `message`.
    pub(crate) fn read(&self, message: &str) {
        let mut all = self.lock();
        if let Some(at) = Self::find(&all, message) {
            if matches!(all[at].at, At::TakenBack) {
                all.remove(at);
            } else {
                all[at].at = At::Read;
            }
        }
    }
}

/// The sender's side.
#[cfg(feature = "automations")]
impl Letters {
    /// `text` of `from`'s, about to go into the inbox.
    pub(super) fn follow(&self, from: &str, text: &str) -> Letter {
        let (read, cost) = oneshot::channel();
        self.lock().push(Kept {
            from: from.to_string(),
            text: text.to_string(),
            at: At::Waiting,
            unread: 0,
            read,
        });
        Letter {
            letters: self.clone(),
            cost,
        }
    }

    /// Take back everything of `from`'s that no turn read.
    pub(super) fn take_back(&self, from: &str) {
        (self.lock()).retain_mut(|kept| kept.from != from || !kept.take_back());
    }

    /// Whose texts the running turn read.
    pub(crate) fn reading(&self) -> Vec<String> {
        let all = self.lock();
        let read = all.iter().filter(|kept| matches!(kept.at, At::Read));
        read.map(|kept| kept.from.clone()).collect()
    }

    /// The running turn ended and cost `usd`: whoever sent what it read
    /// hears so.
    pub(super) fn turn_over(&self, usd: f64) {
        for kept in self
            .lock()
            .extract_if(.., |kept| matches!(kept.at, At::Read))
        {
            let _ = kept.read.send(usd);
        }
    }
}

/// A followed text. Dropped before a turn read it, it is taken back.
#[cfg(feature = "automations")]
#[must_use = "dropped, it is taken back"]
pub(crate) struct Letter {
    letters: Letters,
    cost: oneshot::Receiver<f64>,
}

#[cfg(feature = "automations")]
impl Letter {
    /// Wait for the end of the turn that reads it: what that cost, in USD.
    /// None when it was taken back, or no turn will read it.
    pub(crate) async fn read(mut self) -> Option<f64> {
        (&mut self.cost).await.ok()
    }
}

#[cfg(feature = "automations")]
impl Drop for Letter {
    fn drop(&mut self) {
        self.cost.close();
        (self.letters.lock()).retain_mut(|kept| !kept.read.is_closed() || !kept.take_back());
    }
}
