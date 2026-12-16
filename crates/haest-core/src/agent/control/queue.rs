//! The steering queue: each input with its receipt ([`SteerId`]), and
//! steering the loop took and has not landed yet ([`Unread`]).

use std::sync::atomic::{AtomicU64, Ordering};

use super::AgentControl;
use crate::agent::{InputPart, TurnInput};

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
    part: InputPart,
}

/// The inputs queued, oldest first.
#[derive(Default)]
pub(super) struct Queue {
    entries: Vec<Queued>,
}

impl Queue {
    pub(super) fn push(&mut self, part: InputPart) -> SteerId {
        let id = SteerId::next();
        self.entries.push(Queued { id, part });
        id
    }

    /// The senders' messages queued, oldest first: haest's notes about them
    /// are no input anyone waits on.
    fn messages(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter_map(|q| match &q.part {
            InputPart::Message(text) => Some(text.as_str()),
            _ => None,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.messages().count()
    }

    pub(super) fn texts(&self) -> Vec<String> {
        self.messages().map(str::to_string).collect()
    }

    pub(super) fn contains(&self, id: SteerId) -> bool {
        self.entries.iter().any(|q| q.id == id)
    }

    /// `id` out of the queue: its part, when it was there.
    pub(super) fn remove(&mut self, id: SteerId) -> Option<InputPart> {
        let at = self.entries.iter().position(|q| q.id == id)?;
        Some(self.entries.remove(at).part)
    }

    /// Every input as one turn's input, each its own part, the queue left
    /// empty; None when nothing is queued.
    pub(super) fn take_all(&mut self) -> Option<TurnInput> {
        let taken = std::mem::take(&mut self.entries);
        (!taken.is_empty()).then(|| taken.into_iter().map(|q| q.part).collect())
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
    /// The inputs, oldest first: each lands as a user message of its own.
    pub(crate) fn parts(&self) -> impl Iterator<Item = &InputPart> {
        self.parts.iter().map(|q| &q.part)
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
