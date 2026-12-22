//! The hub's post office: a message to main or to a subagent (one that
//! ended, kept and reopened by it, reopen.rs), whose card a message to main
//! goes on, and a background answer on its way back.

use haest_core::__private::{TaskNotification, TaskStatus};

use super::{Open, SubagentHub, reopen::Taken};
use crate::agents::{
    AgentError, AgentMessage, Ending, MAIN_AGENT, Sender, SubagentEvent, budget,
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
            cwd: kept.cwd.clone(),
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

    /// Background agent `from`'s answer (`text`, how its turn ended:
    /// `end`) goes to whoever started it (`parent`) -- or to main
    /// ([`Inbox::submit_answer`](crate::Inbox::submit_answer)) when main
    /// started it or its starter has finished meanwhile. One for a starter a
    /// resume brings back, not back yet, waits for it. Never fails: an
    /// answer must not be lost to a race.
    ///
    /// It goes as Claude Code's `<task-notification>` block (T172), built
    /// once: what is noted answered is what is handed back, so `taken_in`
    /// finds it in what the starter took in.
    pub(super) fn hand_back(&self, from: &str, parent: &str, end: BackgroundEnd, text: &str) {
        let text = end.notice(from, text);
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

/// How a background member's turn came out, as its starter is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BackgroundEnd {
    /// It answered.
    Finished,
    /// Its turn failed (a model error, a refusal) or ended with no answer.
    Failed,
    /// Something stopped it before it answered (a stop, a cap, its
    /// caller's cancel), or its loop panicked.
    StoppedEarly,
    /// A resume after haest stopped could not start it again.
    CouldNotGoOn,
    /// A reopen could not start it.
    CouldNotBeResumed,
}

impl BackgroundEnd {
    /// How a member whose turn ended so came out.
    pub(super) fn of(ending: &Ending) -> Self {
        match ending {
            Ending::Answered => Self::Finished,
            // A panic is a failure of its own, as a refused call is.
            Ending::Failed { .. } | Ending::Crashed(_) => Self::Failed,
            Ending::Stopped
            | Ending::CallerCancelled
            | Ending::Capped { .. }
            | Ending::Suspended => Self::StoppedEarly,
        }
    }

    /// Member `name`'s `text` (its answer, or why it could not run) in
    /// Claude Code's words for a background agent: its name is the task.
    fn notice(self, name: &str, text: &str) -> String {
        let (status, how) = match self {
            Self::Finished => (TaskStatus::Completed, "finished"),
            Self::Failed => (TaskStatus::Failed, "failed"),
            Self::StoppedEarly => (TaskStatus::Killed, "stopped early"),
            Self::CouldNotGoOn => (TaskStatus::Failed, "could not go on"),
            Self::CouldNotBeResumed => (TaskStatus::Failed, "could not be resumed"),
        };
        TaskNotification::new(name, format!("Agent \"{name}\" {how}"))
            .with_status(status)
            .with_result(text)
            .render()
    }
}

#[cfg(test)]
mod tests {
    use haest_core::testing::task_notifications;

    use super::BackgroundEnd::{self, *};
    use crate::agents::Ending;

    /// T172: each way a background member's turn comes out is Claude
    /// Code's block for its name, its status saying how, the text inside.
    #[test]
    fn every_background_end_is_a_block_for_the_member() {
        let ends: [(BackgroundEnd, &str, &str); 5] = [
            (Finished, "completed", "finished"),
            (Failed, "failed", "failed"),
            (StoppedEarly, "killed", "stopped early"),
            (CouldNotGoOn, "failed", "could not go on"),
            (CouldNotBeResumed, "failed", "could not be resumed"),
        ];
        for (end, status, how) in ends {
            let said = end.notice("scout-1", "a <b> & </task-notification>");
            let [n] = task_notifications(&said).try_into().unwrap();
            assert_eq!(n.task_id, "scout-1");
            assert_eq!(n.status.as_deref(), Some(status));
            assert_eq!(n.summary, format!("Agent \"scout-1\" {how}"));
            assert_eq!(n.result.as_deref(), Some("a <b> & </task-notification>"));
        }
    }

    /// T172 review S1: a member whose turn failed (a model error, a
    /// refusal) failed; one something stopped (StopAgent, a cap, its
    /// caller) was killed.
    #[test]
    fn a_failed_turn_failed_and_a_stopped_one_was_killed() {
        let ends = [
            (Ending::Answered, "completed"),
            (Ending::failed("the model refused", None), "failed"),
            (Ending::Crashed("index out of bounds".into()), "failed"),
            (Ending::Stopped, "killed"),
            (Ending::capped("40 model calls", None), "killed"),
            (Ending::CallerCancelled, "killed"),
        ];
        for (ending, status) in ends {
            let said = BackgroundEnd::of(&ending).notice("scout-1", "why");
            let [n] = task_notifications(&said).try_into().unwrap();
            assert_eq!(n.status.as_deref(), Some(status), "{ending:?}");
            assert_eq!(n.result.as_deref(), Some("why"), "{ending:?}");
        }
    }
}
