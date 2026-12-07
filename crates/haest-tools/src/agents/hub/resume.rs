//! T46: a message to a member that stopped at a cap, while resumes are on
//! (`subagent_resumes`), resumes it: a new turn on its kept history, in the
//! background, under a fresh round of its caps (or the message's budget),
//! its answer handed back to the sender as a background answer is.

use std::panic::AssertUnwindSafe;

use futures::FutureExt;
use haest_core::{__private::panic_message, Agent, caps::SubagentBudgets};

use super::{Open, Seat, SubagentHub};
use crate::agents::{
    AgentError, AgentMessage, Ending, MAIN_AGENT, MemberStart, Sender, SpawnInput, SubagentBudget,
    SubagentEvent, budget, members::Kept, run::Run,
};

impl SubagentHub {
    /// Resume the kept member `message.to` with `message`, and say what to
    /// tell its sender. Refused, and still kept, when it was resumed as
    /// often as one may be, when `max_concurrent` run, or when its budget
    /// does not fit what is left of the conversation's; a start the host
    /// refuses later is handed back to the sender, and it is still kept.
    pub(super) fn resume(&self, message: AgentMessage) -> Result<String, AgentError> {
        let open = Open::begin(&self.0.work);
        // The person writes for main: its answer goes to main.
        let (starter, from_main) = match &message.from {
            Sender::Agent(name) => (name.clone(), name == MAIN_AGENT),
            Sender::Person(_) => (MAIN_AGENT.to_string(), true),
        };
        let (run, kept) = {
            let mut members = self.lock_members();
            let (m, kept) = members.resume(&message.to, &self.0.caps, &self.0.run_id)?;
            let run = Run {
                me: m.me.clone(),
                id: m.id.clone(),
                parent: starter,
                description: kept.description.clone(),
                stop: m.stop.clone(),
                suspend: m.suspend.clone(),
                for_good: None,
                key: None,
                schema: None,
                subagent_type: kept.subagent_type.clone(),
                resumes: Some(kept.resumed + 1),
            };
            (run, kept)
        };
        let input = SpawnInput {
            description: run.description.clone(),
            prompt: format!(
                "{}\n\n{}\n\n[Your last turn stopped at a cap; this message starts a new one, under a fresh round of your caps. What stopped it: {}]",
                message.from.header(),
                message.text,
                kept.why
            ),
            name: Some(run.me.name.clone()),
            model_spec: Some(kept.model_spec.clone()),
            background: true,
            subagent_type: run.subagent_type.clone(),
            budget: self.resume_budget(message.budget, from_main),
            schema: None,
        };
        let history = kept.history.clone();
        let seat = Seat::resumed(self, kept);
        let held = match &input.budget {
            Some(b) => budget::hold(self.0.parent.deps().ledger(), b)?,
            None => None,
        };
        let seat = seat.holding(held);
        let start = MemberStart {
            name: run.me.name.clone(),
            id: run.id.clone(),
            parent: run.parent.clone(),
            depth: run.me.depth,
            model_spec: input.model_spec.clone().unwrap_or_default(),
            caps: self.member_caps(input.budget.as_ref()),
            input,
        };
        let said = format!(
            "Resumed \"{}\": it goes on from its history as a new turn in the background; its answer will arrive as a message.",
            run.me.name
        );
        self.0
            .parent
            .on_subagent(&run.id, SubagentEvent::Message(message));
        let hub = self.clone();
        tokio::spawn(async move {
            // Dropped last: the hub is idle only once the answer is handed back.
            let _open = open;
            let (_, effort) = hub.0.parent.default_model();
            let started = hub.0.parent.start_member(&start, &run.stop);
            let member = match AssertUnwindSafe(started).catch_unwind().await {
                Ok(Ok(member)) => member,
                Ok(Err(e)) => return hub.not_resumed(seat, &run, &e.to_string()),
                Err(p) => {
                    let why = panic_message(p.as_ref()).unwrap_or("a panic");
                    return hub.not_resumed(seat, &run, why);
                }
            };
            let agent = hub.build(&run, &start, effort, &member, history);
            hub.lock_members()
                .attach(&run.me.name, agent.control(), false);
            let seat = seat.started();
            let prompt = start.input.prompt;
            hub.background(seat, run, agent, member, prompt, None).await;
        });
        Ok(said)
    }

    /// A resume's budget: the message's, fitted as a spawn's is; else, while
    /// budgets are on, the caps, held as a spawn's are.
    fn resume_budget(
        &self,
        asked: Option<SubagentBudget>,
        from_main: bool,
    ) -> Option<SubagentBudget> {
        match asked {
            Some(b) => Some(self.fit_budget(b, from_main)),
            None => (self.0.caps.budgets != SubagentBudgets::Off).then(|| self.budget_caps()),
        }
    }

    /// The host refused a resume's start (`why`): it is kept again, as it
    /// was, and its sender reads why.
    fn not_resumed(&self, seat: Seat, run: &Run, why: &str) {
        drop(seat);
        let name = &run.me.name;
        let text = format!("[Agent \"{name}\" could not be resumed]\n\n{why}");
        self.hand_back(name, &run.parent, text);
    }

    /// What a member that stopped at a cap goes on from, while resumes are
    /// on: never one that ran before a restart, nor one whose answer is
    /// typed (it would have nowhere to go).
    pub(super) fn kept(&self, run: &Run, agent: &Agent, ending: &Ending) -> Option<Kept> {
        let Ending::Capped { why, .. } = ending else {
            return None;
        };
        let on = self.0.caps.resumes > 0 && run.schema.is_none();
        let resumed = run.resumes.filter(|_| on)?;
        Some(Kept {
            me: run.me.clone(),
            description: run.description.clone(),
            subagent_type: run.subagent_type.clone(),
            model_spec: agent.model_spec().to_string(),
            history: agent.history().to_vec(),
            why: why.clone(),
            resumed,
        })
    }

    /// What its starter reads below a kept member's answer (`left`
    /// resumes): how to go on with it, and, for main under
    /// `subagent_budgets = main`, that it may raise its caps.
    pub(super) fn resume_note(&self, run: &Run, left: u32) -> String {
        if left == 0 {
            return String::new();
        }
        let raise = self.0.caps.budgets == SubagentBudgets::Main && run.parent == MAIN_AGENT;
        let raise = if raise {
            " SendMessage's budget may give it more than its caps."
        } else {
            ""
        };
        format!(
            "\n\n[\"{}\" stopped at a cap and can be resumed: a SendMessage to it starts a new turn on its history, under a fresh round of its caps (resumes left: {left}); its answer arrives as a message.{raise}]",
            run.me.name
        )
    }
}
