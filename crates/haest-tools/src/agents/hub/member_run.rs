//! One subagent's run inside the hub: build its agent, drive its turn, close
//! its run.

use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
};

use futures::FutureExt;
use haest_core::{
    __private::panic_message, Agent, AgentDeps, AgentOptions, Message, Tools,
    caps::SubagentBudgets, provider::Effort,
};
use tokio_util::sync::CancellationToken;

use super::{Seat, SubagentHub};
use crate::agents::{
    Ending, Member, MemberCaps, MemberEnd, MemberStart, SpawnOutcome, Spend, SubagentBudget,
    SubagentEvent,
    budget::{self, Reach},
    run::{ChildCaps, ChildHooks, ChildPrompt, ChildServices, Run, drive},
    schema::{SchemaHooks, answer_value},
};

impl SubagentHub {
    /// What a subagent's budget is fitted to: the per-agent caps.
    pub(super) fn budget_caps(&self) -> SubagentBudget {
        SubagentBudget {
            usd: self.0.caps.usd,
            time: self.0.caps.time,
        }
    }

    /// How far a budget may go for main (`main`) or a subagent: above the
    /// per-agent caps only for main under `subagent_budgets = main`. The one
    /// place the depth rule is decided: the tools' parameter, a spawn and a
    /// reopen all ask here.
    pub(super) fn reach(&self, main: bool) -> Reach {
        if main && self.0.caps.budgets == SubagentBudgets::Main {
            Reach::Above
        } else {
            Reach::Within
        }
    }

    /// `budget` as its caller (main, or not) may have it, whoever built
    /// it: fitted to the per-agent caps as [`reach`](Self::reach) says.
    pub(super) fn fit_budget(&self, budget: SubagentBudget, main: bool) -> SubagentBudget {
        budget::fit(budget, &self.budget_caps(), self.reach(main))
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
    /// prompt and caps, on its run's model (else the start's), going on from
    /// `history` (a resume's; else empty). No task tools: the task list
    /// belongs to the conversation, not to a helper.
    pub(super) fn build(
        &self,
        run: &Run,
        start: &MemberStart,
        effort: Option<Effort>,
        member: &Member,
        history: Vec<Message>,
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
        // Its own deps keep their hooks, and route by the conversation's key
        // when they name none; the conversation's are lent, persisting nothing.
        let own = member.deps().map(|own| {
            match (own.routing_key(), self.0.parent.deps().routing_key()) {
                (None, Some(key)) => own.with_routing_key(key),
                _ => own,
            }
        });
        let base = own.unwrap_or_else(|| {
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
        // It routes by its name: one member for the conversation, across a
        // restart, where its id is this process's.
        let mut opts =
            (AgentOptions::new(model_spec).with_history(history)).with_agent(&run.me.name);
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
        let keeps_unread =
            suspended || (out.ending == Ending::CallerCancelled && run.key.is_some());
        self.0
            .parent
            .on_subagent(&run.id, SubagentEvent::Stopped { ok: out.ok() });
        // Leave first: from here a message for it is refused, not lost. It
        // is kept to be reopened only once the host heard its end, below.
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
        self.end_run(member, end, &run.id).await;
        // Kept only now: a reopen starts a new run of the host's, which must
        // come after this one's end. One kept says it can be reopened.
        // A member whose durable run goes on later is not kept: that run
        // is its one owner (a second, stale copy would be reopened beside it).
        let left = if keeps_unread {
            // Its durable run is its one owner: no copy of it on disk either.
            self.unpersist(&run.me.name).await;
            0
        } else {
            self.keep(&run, &agent, &ending).await
        };
        // What reached it as it ended and was not kept with it is told as
        // any message after its end is: unread.
        let queued = self.lock_members().release(&run.me.name);
        let after = if keeps_unread {
            String::new()
        } else {
            unread_after(&run.me.name, &queued)
        };
        let late = if keeps_unread {
            merged(late, queued)
        } else {
            late
        };
        let text = text + &after + &self.reopen_note(&run, left, &ending);
        let resumable = run.key.is_some();
        let out = SpawnOutcome {
            text,
            cost_usd,
            resumable,
            value,
            ending,
        };
        (out, keeps_unread.then_some(late))
    }

    /// [`build`](Self::build), a panic in the host's callbacks caught: the
    /// host's run (`member`, handed back with the agent) hears its end as
    /// crashed first, then the panic goes back for the caller to raise (a
    /// spawn's caller) or tell (a reopen's sender).
    pub(super) async fn build_or_end(
        &self,
        run: &Run,
        start: &MemberStart,
        effort: Option<Effort>,
        member: Member,
        history: Vec<Message>,
    ) -> Result<(Agent, Member), Box<dyn Any + Send>> {
        let built = catch_unwind(AssertUnwindSafe(|| {
            self.build(run, start, effort, &member, history)
        }));
        let p = match built {
            Ok(agent) => return Ok((agent, member)),
            Err(p) => p,
        };
        let why = panic_message(p.as_ref()).unwrap_or("a panic").to_string();
        let end = MemberEnd {
            ending: Ending::Crashed(why),
            answer: String::new(),
            spend: Spend::default(),
        };
        self.end_run(member, end, &run.id).await;
        Err(p)
    }

    /// The host's run of member `id` hears `end`. A host's end that panics
    /// must not lose the answer: the panic is logged, never raised.
    pub(super) async fn end_run(&self, member: Member, end: MemberEnd, id: &str) {
        if let Err(p) = AssertUnwindSafe(member.into_run().end(end))
            .catch_unwind()
            .await
        {
            let why = panic_message(p.as_ref()).unwrap_or("a panic");
            let log = format!("subagent {id}: its run's end panicked: {why}");
            self.0.parent.deps().services().debug(&log);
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
