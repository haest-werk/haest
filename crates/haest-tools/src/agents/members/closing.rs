//! T144: a member whose turn just ended and whose keeping is not decided
//! (between [`Members::leave`] and the hub's `keep`): what reaches it waits
//! here, and is read by its next turn if it is kept.

use std::mem;

use super::{AgentError, Members, kept::only_main};
use crate::agents::AgentMessage;

/// A member whose turn ended and whose keeping is not decided yet.
pub(in crate::agents) struct Closing {
    /// Its card.
    id: String,
    /// What reached it meanwhile, read by its next turn once it is kept.
    queue: Vec<String>,
    /// Main's first message to it: once it is kept it is resumed with it, as
    /// if the message had come a moment later.
    resume: Option<AgentMessage>,
}

impl Closing {
    pub(super) fn new(id: String) -> Self {
        Self {
            id,
            queue: Vec::new(),
            resume: None,
        }
    }
}

/// What reached a member as its turn ended, once its keeping is decided.
#[derive(Default)]
pub(in crate::agents) struct Released {
    /// Messages for its next turn (unread when it is not kept).
    pub queue: Vec<String>,
    /// Main's message that resumes it when kept (unread when it is not).
    pub resume: Option<AgentMessage>,
}

impl Members {
    /// `message` (framed as `body`) for `name`, whose turn just ended and
    /// whose keeping is not decided: it waits, never lost. Main's first one
    /// resumes the member once it is kept; a peer's is refused, as it is a
    /// moment later (only main resumes). The member's id, for the parent's
    /// card, and whether this message is the one that resumes it (the resume
    /// tells the card itself); None when `name` is not closing.
    ///
    /// # Errors
    ///
    /// A peer's message.
    pub(in crate::agents) fn queue_closing(
        &mut self,
        message: &AgentMessage,
        body: String,
        from_main: bool,
    ) -> Result<Option<(String, bool)>, AgentError> {
        let name = &message.to;
        let Some(c) = self.closing.get_mut(name) else {
            return Ok(None);
        };
        if !from_main {
            return Err(only_main(name));
        }
        let resumes = c.resume.is_none();
        match c.resume {
            None => c.resume = Some(message.clone()),
            Some(_) => c.queue.push(body),
        }
        Ok(Some((c.id.clone(), resumes)))
    }

    /// What `name`'s keeping leaves of what reached it as it ended: the
    /// messages (none when it was kept, its next turn reads them) and main's
    /// resuming message.
    pub(in crate::agents) fn release(&mut self, name: &str) -> Released {
        match self.closing.remove(name) {
            Some(c) => Released {
                queue: c.queue,
                resume: c.resume,
            },
            None => Released::default(),
        }
    }

    /// `name`'s queue moves to its kept card: its next turn reads them.
    pub(super) fn take_queue(&mut self, name: &str) -> Vec<String> {
        self.closing
            .get_mut(name)
            .map(|c| mem::take(&mut c.queue))
            .unwrap_or_default()
    }
}
