//! The end of one member's run inside the hub: the host hears it, the member
//! is kept to be resumed (or not), and what reached it as it ended is told,
//! or resumes it.

use serde_json::Value;

use super::{SubagentHub, post::BackgroundEnd};
use crate::agents::{
    AgentMessage, MAIN_AGENT, Member, MemberEnd, SpawnOutcome, members::Released, run::Run,
};
use haest_core::Agent;

/// What a member's run knows of its turn once it is over.
pub(super) struct Over {
    /// The call's text: its answer, with what is to be told below it.
    pub text: String,
    /// A typed answer's value.
    pub value: Option<Value>,
    /// What reached it after its answer, unread.
    pub late: Option<String>,
    /// It was suspended to go on later (its durable run is its one owner).
    pub keeps_unread: bool,
}

impl SubagentHub {
    /// `end` is heard by the host's run (`member`), then the member is kept
    /// to be resumed, or not, and its call's outcome is made; with, when
    /// it was suspended to go on later, what had reached it unread.
    pub(super) async fn close_run(
        &self,
        run: &Run,
        agent: Agent,
        member: Member,
        end: MemberEnd,
        over: Over,
    ) -> (SpawnOutcome, Option<Option<String>>) {
        let Over {
            text,
            value,
            late,
            keeps_unread,
        } = over;
        let (ending, cost_usd) = (end.ending.clone(), end.spend.usd());
        let kept = self.end_run(member, end, &run.id).await;
        let told = (kept.as_ref())
            .map(|kept| format!("\n\n{}", kept.note))
            .unwrap_or_default();
        // Kept only now: a reopen starts a new run of the host's, which must
        // come after this one's end. One kept says it can be reopened.
        // A member whose durable run goes on later is not kept: that run
        // is its one owner (a second, stale copy would be reopened beside it).
        let left = if keeps_unread {
            // Its durable run is its one owner: no copy of it on disk either.
            self.unpersist(&run.me.name).await;
            0
        } else {
            self.keep(run, agent, &ending).await
        };
        // What reached it as it ended and was not kept with it is told as
        // any message after its end is: unread. Main's message that
        // resumes it (T144 F11) does so once it is kept, as if it had come
        // a moment later.
        let Released { mut queue, resume } = self.lock_members().release(&run.me.name);
        let resume = match resume {
            Some(m) if left > 0 => Some(m),
            Some(m) => {
                queue.push(m.from.frame(&m.text));
                None
            }
            None => None,
        };
        let after = if keeps_unread {
            String::new()
        } else {
            unread_after(&run.me.name, &queue)
        };
        let late = if keeps_unread {
            merged(late, queue)
        } else {
            late
        };
        let text = text + &told + &after + &self.reopen_note(run, left, &ending);
        if let Some(message) = resume {
            self.resume_late(message);
        }
        let out = SpawnOutcome {
            text,
            cost_usd,
            resumable: run.key.is_some(),
            value,
            ending,
            left: kept.map(|kept| kept.cwd),
        };
        (out, keeps_unread.then_some(late))
    }

    /// Main's message that reached a member as its turn ended resumes it,
    /// now that it is kept; a resume that cannot start is told to main.
    fn resume_late(&self, message: AgentMessage) {
        let name = message.to.clone();
        if let Err(e) = self.post(message) {
            let why = e.to_string();
            self.hand_back(&name, MAIN_AGENT, BackgroundEnd::CouldNotBeResumed, &why);
        }
    }
}

/// What reached `name` as its turn ended, told after its answer.
fn unread_after(name: &str, queued: &[String]) -> String {
    if queued.is_empty() {
        return String::new();
    }
    format!(
        "\n\n[messages that reached \"{name}\" as it finished, unread:]\n{}",
        queued.join("\n")
    )
}

/// `late` and `queued`, one text; None when neither says anything.
fn merged(late: Option<String>, queued: Vec<String>) -> Option<String> {
    let all: Vec<String> = late.into_iter().chain(queued).collect();
    (!all.is_empty()).then(|| all.join("\n"))
}
