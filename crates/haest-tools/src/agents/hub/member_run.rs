//! One subagent's run inside the hub: build its agent, drive its turn, close
//! its run.

use std::{panic::AssertUnwindSafe, sync::PoisonError};

use futures::FutureExt;
use haest_core::{
    __private::panic_message, Agent, AgentDeps, AgentOptions, Tools, provider::Effort,
};
use tokio_util::sync::CancellationToken;

use super::SubagentHub;
use crate::agents::{
    Ending, Member, MemberCaps, MemberEnd, MemberStart, SpawnOutcome, SubagentBudget,
    SubagentEvent,
    run::{ChildCaps, ChildHooks, ChildPrompt, ChildServices, Run, drive},
    schema::{SchemaHooks, answer_value},
};

/// A member's place in the hub's table, given back however its spawn or its
/// run stops: at its end, or when its future is dropped (a host's timeout, a
/// runtime shutting down) or a panic unwinds through it (the host's
/// `start_member`, or one of its callbacks). Without it the member stays
/// Running for good, and `max_concurrent` refuses every later spawn.
pub(super) struct Seat {
    hub: SubagentHub,
    /// None once given back.
    name: Option<String>,
    /// Its run started: it leaves (its name stays taken). Before that it is
    /// forgotten (its name is free again).
    started: bool,
}

impl Seat {
    /// The seat `name` just reserved; forgotten unless its run starts.
    pub(super) fn reserved(hub: &SubagentHub, name: &str) -> Self {
        Self {
            hub: hub.clone(),
            name: Some(name.to_string()),
            started: false,
        }
    }

    /// Its run starts: from here on it leaves, never forgotten.
    pub(super) fn started(mut self) -> Self {
        self.started = true;
        self
    }

    /// Its turn ended: it leaves now.
    fn leave(mut self) {
        if let Some(name) = self.name.take() {
            self.hub.lock_members().leave(&name);
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let Some(name) = self.name.take() else {
            return;
        };
        // This runs while a panic unwinds too: a poisoned table is still the
        // table, and a second panic here would abort the process.
        let members = &self.hub.0.members;
        let mut members = members.lock().unwrap_or_else(PoisonError::into_inner);
        if self.started {
            members.leave(&name);
        } else {
            members.forget(&name);
        }
    }
}

impl SubagentHub {
    /// What a subagent's budget is clamped to: the per-agent caps.
    pub(super) fn budget_caps(&self) -> SubagentBudget {
        SubagentBudget {
            usd: self.0.caps.usd,
            time: self.0.caps.time,
        }
    }

    /// A member's caps: the per-agent caps, with a budget's spend and time.
    pub(super) fn member_caps(&self, budget: Option<&SubagentBudget>) -> MemberCaps {
        let caps = MemberCaps::from(self.0.caps);
        match budget {
            Some(b) => MemberCaps {
                usd: b.usd,
                time: b.time,
                ..caps
            },
            None => caps,
        }
    }

    /// Hand the parent the running set, put under the table's lock and
    /// handed over with it released: in the order of the changes, so the
    /// last set it hears is the hub's.
    fn report_activity(&self) {
        {
            let members = self.lock_members();
            let ids = members.running().map(|m| m.id.clone()).collect();
            self.0.activity.put(ids);
        }
        let parent = &self.0.parent;
        self.0.activity.deliver(|ids| parent.on_activity(ids));
    }

    /// The agent for `run`: its run's deps (else the conversation's) with its
    /// own tools (its kind's,
    /// [`SubagentParent::subagent_tools`](crate::SubagentParent::subagent_tools)),
    /// prompt and caps, on its run's model (else the start's). No task tools:
    /// the task list belongs to the conversation, not to a helper.
    pub(super) fn build(
        &self,
        run: &Run,
        start: &MemberStart,
        effort: Option<Effort>,
        member: &Member,
    ) -> Agent {
        let mut tools: Tools = self
            .0
            .parent
            .subagent_tools(start.input.subagent_type.as_deref())
            .into_iter()
            .filter(|t| crate::BuiltinTool::of(t.name()) != Some(crate::BuiltinTool::Tasks))
            .collect();
        tools.extend(self.tools_for(&run.me));
        let source = self.0.parent.tool_source(tools);
        let member = member.run();
        let model_spec = member
            .model_spec()
            .unwrap_or_else(|| start.model_spec.clone());
        let caps = member.caps().unwrap_or(start.caps);
        // The note tells the member what it runs on: its run's model spec and caps.
        let runs = MemberStart {
            model_spec: model_spec.clone(),
            caps,
            ..start.clone()
        };
        let note = self.0.parent.subagent_note(&runs);
        // Its own deps keep their hooks; the conversation's are lent, persisting nothing.
        let base = member.deps().unwrap_or_else(|| {
            let base = self.0.parent.deps();
            let hooks = ChildHooks {
                hooks: base.hooks().clone(),
            };
            let services = ChildServices {
                services: base.services().clone(),
                parent: self.0.parent.clone(),
                id: run.id.clone(),
            };
            base.with_hooks(hooks).with_services(services)
        });
        // A typed answer is checked before its turn ends, whoever runs it,
        // as many times as the host says.
        let base = match &start.input.schema {
            Some(schema) => {
                let retries = self.0.parent.agent_tool_options().schema_retries;
                let hooks = SchemaHooks::new(base.hooks().clone(), schema.clone(), retries);
                base.with_hooks(hooks)
            }
            None => base,
        };
        let child_caps = ChildCaps {
            caps: base.turn_caps().clone(),
            subagent: caps,
        };
        let prompt = ChildPrompt {
            parent: self.0.parent.clone(),
            model_spec: model_spec.clone(),
            tools: source.clone(),
            note,
        };
        // Its calls carry its id: a provider that numbers its calls per
        // answer gives them the ids its parent's have.
        let deps =
            AgentDeps::new(base.with_turn_caps(child_caps), source, prompt).with_subagent(&run.id);
        let mut opts = AgentOptions::new(model_spec);
        if let Some(effort) = effort {
            opts = opts.with_effort(effort);
        }
        Agent::new(deps, opts)
    }

    /// Run `agent`'s one turn on `prompt` (a durable run under `run.key`,
    /// when it has one), reporting it to the parent, then give back its
    /// `seat` and close its run (`member`); the answer, with any message that
    /// arrived after it finished appended unread, and, when it was suspended
    /// to go on later (by a suspend, or in a durable run by its caller's
    /// stop), what had reached it that it had not read (`Some(None)`:
    /// nothing).
    pub(super) async fn run_member(
        &self,
        seat: Seat,
        run: Run,
        mut agent: Agent,
        member: Member,
        prompt: String,
        caller: Option<CancellationToken>,
    ) -> (SpawnOutcome, Option<Option<String>>) {
        self.report_activity();
        let started = SubagentEvent::Started {
            name: run.me.name.clone(),
            parent: run.parent.clone(),
            description: run.description.clone(),
        };
        self.0.parent.on_subagent(&run.id, started);
        let parent = &*self.0.parent;
        // What it takes in may be a durable background answer owed.
        let taken_in = |text: &str| self.taken_in(text);
        let out = drive(
            &mut agent,
            &prompt,
            &run,
            caller.as_ref(),
            parent,
            &taken_in,
        )
        .await;
        let suspended = out.ending == Ending::Suspended;
        // A durable member whose caller stopped was suspended too (`drive`):
        // when its caller was, its call keeps no result, so what it had not
        // read is kept for it as well as told in its answer.
        let kept = suspended || (out.ending == Ending::CallerCancelled && run.key.is_some());
        self.0
            .parent
            .on_subagent(&run.id, SubagentEvent::Stopped { ok: out.ok() });
        // Leave first: from here a message for it is refused, not lost.
        seat.leave();
        let late = agent.control().take_queued();
        self.report_activity();
        let unread = match &late {
            Some(late) if !suspended => format!(
                "\n\n[messages that reached \"{}\" after it finished, unread:]\n{late}",
                run.me.name
            ),
            _ => String::new(),
        };
        // A typed answer: the value its answer is, or why it is none.
        let (value, mismatch) = match (&run.schema, out.ok()) {
            (Some(schema), true) => match answer_value(&out.text, schema) {
                Ok(value) => (Some(value), None),
                Err(why) => (None, Some(why)),
            },
            _ => (None, None),
        };
        let why = (mismatch.as_ref())
            .map(|why| format!("\n\n[its answer does not match the schema: {why}]"))
            .unwrap_or_default();
        let answer = format!("{}{why}{unread}", out.text);
        // The call's text opens with that only when an answer was checked
        // and did not match: one that never answered says what happened.
        let text = match mismatch {
            Some(_) => format!("No answer that matches the schema.\n\n{answer}"),
            None => answer.clone(),
        };
        let cost_usd = out.spend.usd();
        let ending = out.ending.clone();
        let end = MemberEnd {
            ending: out.ending,
            answer,
            spend: out.spend,
        };
        // A host's end that panics must not lose the answer (a background one is handed back next).
        if let Err(p) = AssertUnwindSafe(member.into_run().end(end))
            .catch_unwind()
            .await
        {
            let why = panic_message(p.as_ref()).unwrap_or("a panic");
            let log = format!("subagent {}: its run's end panicked: {why}", run.id);
            self.0.parent.deps().services().debug(&log);
        }
        let resumable = run.key.is_some();
        let out = SpawnOutcome {
            text,
            cost_usd,
            resumable,
            value,
            ending,
        };
        (out, kept.then_some(late))
    }
}
