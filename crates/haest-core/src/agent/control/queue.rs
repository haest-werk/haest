//! The steering queue: each input with its receipt ([`SteerId`]), and
//! steering the loop took and has not landed yet ([`Unread`]).

use std::sync::atomic::{AtomicU64, Ordering};

use super::AgentControl;

/// The receipt for one input [`AgentControl::steer`] queued: what
/// [`AgentControl::withdraw`] takes back and [`AgentControl::is_queued`]
/// asks after. Each steer gets its own, unique in the process, so two
/// inputs with the same text are told apart, and a receipt from one
/// control never names another's input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SteerId(u64);

impl SteerId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// One queued input.
struct Queued {
    id: SteerId,
    text: String,
}

/// The inputs queued, oldest first.
#[derive(Default)]
pub(super) struct Queue {
    entries: Vec<Queued>,
}

impl Queue {
    pub(super) fn push(&mut self, text: String) -> SteerId {
        let id = SteerId::next();
        self.entries.push(Queued { id, text });
        id
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn texts(&self) -> Vec<String> {
        self.entries.iter().map(|q| q.text.clone()).collect()
    }

    pub(super) fn contains(&self, id: SteerId) -> bool {
        self.entries.iter().any(|q| q.id == id)
    }

    /// `id` out of the queue: its text, when it was there.
    pub(super) fn remove(&mut self, id: SteerId) -> Option<String> {
        let at = self.entries.iter().position(|q| q.id == id)?;
        Some(self.entries.remove(at).text)
    }

    /// Every input's text, joined by blank lines, the queue left empty; None
    /// when nothing is queued.
    pub(super) fn take_joined(&mut self) -> Option<String> {
        let taken = std::mem::take(&mut self.entries);
        (!taken.is_empty()).then(|| join(&taken))
    }

    /// Every input, the queue left empty, for the loop to land
    /// ([`AgentControl::take_unread`]).
    pub(super) fn take_unread(&mut self, control: &AgentControl) -> Option<Unread> {
        let parts = std::mem::take(&mut self.entries);
        (!parts.is_empty()).then(|| Unread {
            control: control.clone(),
            parts,
            landed: false,
        })
    }
}

fn join(parts: &[Queued]) -> String {
    let texts: Vec<&str> = parts.iter().map(|q| q.text.as_str()).collect();
    texts.join("\n\n")
}

/// Steering taken from the queue ([`AgentControl::take_unread`]) and not
/// landed yet: dropped before it landed (the time cap cut the step while it
/// loaded the steering's media, or the person stopped meanwhile), it goes
/// back at the front of the queue as the inputs it was, each with its own
/// receipt.
pub(crate) struct Unread {
    control: AgentControl,
    parts: Vec<Queued>,
    landed: bool,
}

impl Unread {
    /// The inputs as one user message, joined by blank lines, as
    /// [`AgentControl::take_queued`] joins them.
    pub(crate) fn text(&self) -> String {
        join(&self.parts)
    }

    /// The steering is in history: nothing goes back.
    pub(crate) fn landed(mut self) {
        self.landed = true;
    }
}

impl Drop for Unread {
    fn drop(&mut self) {
        if !self.landed {
            let parts = std::mem::take(&mut self.parts);
            self.control.inner.queue().entries.splice(0..0, parts);
        }
    }
}
