//! The hub's post office: a message to main or to a subagent (one that
//! ended, kept and reopened by it, reopen.rs), whose card a message to main
//! goes on, and a background answer on its way back.

use super::{Open, SubagentHub, reopen::Taken};
use crate::agents::{
    AgentError, AgentMessage, MAIN_AGENT, Sender, SubagentEvent, budget,
    members::{Moment, Reseated, Status},
    run::Run,
};

impl SubagentHub {
    /// `text` for the running subagent of id `id`, read at its next step:
    /// a notice of something it started (its background job ended). Given
    /// back when no subagent of that id runs, for the caller to take
    /// elsewhere.
    pub(crate) fn tell_running(&self, id: &str, text: String) -> Result<(), String> {
        let mut members = self.lock_members();
        match members
            .live_mut()
            .find(|m| m.id == id && m.status == Status::Running)
        {
            Some(m) => {
                m.steer(text);
                Ok(())
            }
            None => Err(text),
        }
    }

    /// [`AgentDirectory::deliver`](crate::AgentDirectory::deliver), as
    /// hub.rs says it: to main, to a running subagent, or a reopen.
    pub(super) fn post(&self, message: AgentMessage) -> Result<String, AgentError> {
        let AgentMessage { from, to, text, .. } = &message;
        let body = from.frame(text);
        if to == MAIN_AGENT {
            self.0.parent.submit(body);
            let id = self.id_of(from);
            self.0
                .parent
                .on_subagent(&id, SubagentEvent::Message(message));
            return Ok("Delivered to main.".into());
        }
        // A reopen holds its budget on the conversation's ledger, asked of
        // the parent before the table is locked: no host code runs under it.
        let ledger = (self.0.caps.resumes > 0)
            .then(|| self.0.parent.deps().ledger().cloned())
            .flatten();
        // An agent's message that does not wake the member up finds it hot or
        // is refused (T148); the person's own message is its own say. Its
        // moment is read before the table is locked, as the host's clock is.
        let unwoken = (!message.wake_up
            && matches!(from, Sender::Agent(_))
            && self.0.caps.wake_after.checks())
        .then(|| Moment::now(self.0.parent.deps().clock()));
        let mut members = self.lock_members();
        if let Some(m) = members.get_mut(to).filter(|m| m.status == Status::Running) {
            m.steer(body);
            let (id, said) = (
                m.id.clone(),
                format!("Delivered to \"{to}\"; it reads it at its next step."),
            );
            drop(members);
            self.0
                .parent
                .on_subagent(&id, SubagentEvent::Message(message));
            return Ok(said);
        }
        // The person writes for main; any other agent is a peer.
        let from_main = !matches!(from, Sender::Agent(name) if name != MAIN_AGENT);
        let given = self.reopen_budget(message.budget);
        let hold = || match &given {
            Some(b) => budget::hold(ledger.as_ref(), b),
            None => Ok(None),
        };
        let open = Open::begin(&self.0.work);
        let (caps, run_id) = (&self.0.caps, &self.0.run_id);
        let Some(Reseated { member, kept, held }) =
            members.take_kept(to, caps, run_id, from_main, unwoken, hold)?
        else {
            // Its turn has just ended and the hub is deciding whether to keep
            // it: the message waits for that, never refused (a peer's is, as
            // it is a moment later), and main's resumes it once it is kept.
            if let Some((id, resumes)) = members.queue_closing(&message, body, from_main)? {
                drop(members);
                let said = format!(
                    "Delivered to \"{to}\": its turn has just ended; it resumes with this message once it is kept, or reads it when it is resumed."
                );
                if !resumes {
                    let event = SubagentEvent::Message(message);
                    self.0.parent.on_subagent(&id, event);
                }
                return Ok(said);
            }
            let (name, running) = (to.to_string(), members.reachable());
            return Err(if members.known(to) {
                AgentError::Finished { name, running }
            } else {
                AgentError::UnknownAgent { name, running }
            });
        };
        let (description, kind) = (kept.description.clone(), kept.subagent_type.clone());
        let reopened = Some(kept.reopened + 1);
        let run = Run {
            omit_context: kept.omit_context,
            ..Run::new(member, MAIN_AGENT.into(), description, kind, reopened)
        };
        drop(members);
        let taken = Taken {
            run,
            kept,
            held,
            budget: given,
        };
        Ok(self.reopen(message, taken, open))
    }

    /// Whose card a message to main goes on: its sender's, or main's.
    pub(super) fn id_of(&self, sender: &Sender) -> String {
        let Sender::Agent(name) = sender else {
            return MAIN_AGENT.to_string();
        };
        let mut members = self.lock_members();
        members
            .get_mut(name)
            .map_or_else(|| MAIN_AGENT.to_string(), |m| m.id.clone())
    }

    /// Background agent `from`'s answer goes to whoever started it
    /// (`parent`) -- or to main
    /// ([`Inbox::submit_answer`](crate::Inbox::submit_answer)) when main
    /// started it or its starter has finished meanwhile. One for a starter a
    /// resume brings back, not back yet, waits for it. Never fails: an
    /// answer must not be lost to a race.
    pub(super) fn hand_back(&self, from: &str, parent: &str, text: String) {
        let mut members = self.lock_members();
        members.answered(from, &text);
        if let Some(p) = members
            .get_mut(parent)
            .filter(|p| p.status == Status::Running)
        {
            p.steer(text);
        } else if members.awaits(parent) {
            members.hold(parent, text);
        } else {
            drop(members);
            self.0.parent.submit_answer(text);
        }
    }
}
