//! One spawn: the caps, the seat, the parent's start, the member's agent,
//! and its run, in the foreground or the background; durable when its call
//! is ([`Journal`]).

use haest_core::{Agent, error::report};
use tokio_util::sync::CancellationToken;

use super::{
    Open, Seat, SubagentHub,
    durable::{AgentRecord, Journal, MemberRecord, budget_of, started_text},
    member_run::place,
    post::BackgroundEnd,
};
use crate::agents::{
    AgentError, AgentRef, Ending, Member, MemberEnd, MemberStart, SpawnInput, SpawnOutcome, Spend,
    budget, run::Run, schema,
};

impl SubagentHub {
    /// A member started that does not run: its run hears it failed, `why`,
    /// and the call is refused with it.
    async fn refuse(&self, member: Member, why: String, id: &str) -> AgentError {
        let end = MemberEnd {
            ending: Ending::failed(why.clone(), None),
            answer: String::new(),
            spend: Spend::default(),
        };
        self.end_run(member, end, id).await;
        AgentError::Refused(why)
    }

    /// Whether the member `input` starts leaves out the instruction files:
    /// its call's choice, else its kind's
    /// ([`SubagentTypes::omits_context`](crate::SubagentTypes::omits_context)),
    /// else it keeps them.
    fn omits_context(&self, input: &SpawnInput) -> bool {
        input.omit_context.unwrap_or_else(|| {
            let types = self.0.parent.agent_tool_options().types;
            // As the Agent tool names the default kind for a call that names none.
            let kind = input.subagent_type.as_deref();
            types.is_some_and(|t| t.omits_context(kind.unwrap_or_else(|| t.default_kind())))
        })
    }

    /// Run a member for `from` ([`AgentDirectory::spawn`](crate::AgentDirectory::spawn)),
    /// kept in its call's durable run when `journal` says so: recorded
    /// before it runs, its turn a durable run of its own, or, for a call
    /// run again, the member it recorded going on.
    pub(super) async fn start(
        &self,
        from: &AgentRef,
        input: SpawnInput,
        cancel: &CancellationToken,
        journal: Option<Journal>,
    ) -> Result<SpawnOutcome, AgentError> {
        // A typed answer is the call's result: in the background it would
        // have nowhere to go. A type JSON Schema does not have would fail
        // every answer, after the whole task.
        if let Some(s) = &input.schema {
            let why = if input.background {
                Some(schema::NOT_IN_BACKGROUND.to_string())
            } else {
                schema::unknown_type_in(s)
            };
            if let Some(why) = why {
                return Err(AgentError::Refused(why));
            }
        }
        // In flight until its answer is back, however it ends (refused too).
        let open = Open::begin(&self.0.work);
        let resumed = journal.as_ref().and_then(|j| j.resumed.clone());
        // Settled once: the call's choice, else its kind's. A member a
        // restart takes on comes with the choice its record kept.
        let omit_context = self.omits_context(&input);
        // One that ran before goes on where it was; its call, run again,
        // asks for no second place.
        let (isolation, cwd) = match &resumed {
            Some(r) => (None, r.cwd.clone()),
            None => (input.isolation, self.lock_members().cwd_of(&from.name)),
        };
        let input = SpawnInput {
            omit_context: Some(omit_context),
            isolation,
            ..input
        };
        // A budget is fitted here, whoever built the input: within the
        // per-agent caps, or above them only for main under
        // `subagent_budgets = main`. Its USD is held first, released when
        // the member ends (or never starts). One that goes on after a stop
        // is never refused for it: it fitted when it started.
        let budget = (input.budget).map(|b| self.fit_budget(b, from.depth == 0));
        let deps = self.0.parent.deps();
        let held = match (&budget, &resumed) {
            (Some(b), None) => budget::hold(deps.ledger(), b)?,
            (Some(b), Some(_)) => budget::hold_resumed(deps.ledger(), b),
            (None, _) => None,
        };
        let mut run = {
            let mut members = self.lock_members();
            let had = (resumed.as_ref())
                .and_then(|r| members.reopened_of(&r.name))
                .unwrap_or(0);
            let m = match &resumed {
                // It ran before a restart: its own name, its seat again,
                // and first what it had not read when it stopped.
                Some(r) => {
                    let unread = journal.as_ref().and_then(|j| j.unread.clone());
                    members.restore(&r.name, r.depth, &self.0.run_id, unread)?
                }
                None => members.reserve(from, &input, &self.0.caps, &self.0.run_id)?,
            };
            let (description, kind) = (input.description.clone(), input.subagent_type.clone());
            // One that ran before a restart is kept to be reopened only where
            // its ended turns are on disk: it goes on from its durable run
            // (its history whole), and counts the reopens it had.
            let reopened = match &resumed {
                None => Some(0),
                Some(_) => self.sidechains().is_some().then_some(had),
            };
            Run {
                for_good: journal.as_ref().and_then(|j| j.for_good.clone()),
                schema: input.schema.clone(),
                omit_context,
                ..Run::new(m, from.name.clone(), description, kind, reopened)
            }
        };
        // Given back however this spawn or the member's run stops, its USD
        // free again before its answer is read.
        let seat = Seat::reserved(self, &run.me.name, held);
        // (After the seat, so a dropped future still gives it back.) Its durable run owns it from here: a copy of it kept on disk is
        // dropped now, never left beside a run that may be killed (F16).
        if resumed.is_some() {
            self.unpersist(&run.me.name).await;
        }
        // The parent is asked with the table unlocked: it may call the hub back.
        let (main_spec, effort) = self.0.parent.default_model();
        // A name the call gives (`haiku`) is the spec it stands for, on the
        // provider the subagent would run on otherwise where that one serves
        // it. One the resolver cannot use stays as given: the host's run may
        // name its own spec for it (`MemberRun::model_spec`).
        let (model_spec, unusable) = match input.model_spec.clone() {
            None => (main_spec, None),
            Some(name) => match deps.models().model_spec_for(&name, Some(&main_spec)) {
                Ok(spec) => (spec, None),
                Err(e) => (name, Some(e)),
            },
        };
        let start = MemberStart {
            name: run.me.name.clone(),
            id: run.id.clone(),
            parent: run.parent.clone(),
            depth: run.me.depth,
            model_spec,
            caps: self.member_caps(budget.as_ref()),
            input: SpawnInput { budget, ..input },
            cwd,
        };
        // A refusal, a panic in the host's start or this future dropped while
        // it runs: the seat is forgotten, the name free again.
        let member = self.0.parent.start_member(&start, cancel).await?;
        // A panic in the host's callbacks while its agent is built is the
        // caller's, as before; the host's run hears its end first.
        let built = self.build_or_end(&run, &start, effort, member, Vec::new());
        let (agent, member) = built.await.unwrap_or_else(|p| std::panic::resume_unwind(p));
        // A name the resolver could not use runs only on a spec the host's
        // run named for it.
        if let Some(e) = unusable.filter(|_| agent.model_spec() == start.model_spec) {
            return Err(self.refuse(member, report(&e), &run.id).await);
        }
        if isolation.is_some() && member.run().cwd().is_none() {
            let why = "this conversation has no place of its own for a subagent (`isolation`)";
            return Err(self.refuse(member, why.into(), &run.id).await);
        }
        run.cwd = place(&member, &start);
        // Durable only where the member's run can be kept.
        let journal = journal.filter(|_| agent.deps().shared().run_store().is_some());
        let key = journal.as_ref().map(|j| j.key_for(&run.me.name));
        if let (Some(j), Some(key), None) = (&journal, &key, &resumed) {
            let record = AgentRecord::Started(MemberRecord {
                name: run.me.name.clone(),
                key: key.clone(),
                run: j.run.clone(),
                parent: run.parent.clone(),
                depth: run.me.depth,
                model_spec: agent.model_spec().to_string(),
                description: start.input.description.clone(),
                prompt: start.input.prompt.clone(),
                subagent_type: start.input.subagent_type.clone(),
                omit_context,
                cwd: run.cwd.clone(),
                budget: budget_of(&start.input),
                background: start.input.background,
                schema: start.input.schema.clone(),
            });
            // Write-ahead: a member whose start did not land never runs, so
            // a resume never runs one twice.
            if let Err(e) = j.recorder.record(&record).await {
                let why = format!(
                    "agent \"{}\" could not be recorded before it started, so it did not: {}",
                    run.me.name,
                    report(&e)
                );
                return Err(self.refuse(member, why, &run.id).await);
            }
        }
        let durable = key.is_some();
        run.key = key;
        let name = run.me.name.clone();
        {
            let mut members = self.lock_members();
            members.attach(&name, agent.control(), durable, run.cwd.clone());
            // Its answer is owed till its starter takes it in.
            if let (Some(j), true) = (&journal, start.input.background) {
                members.owe(&name, j.recorder.clone());
            }
        }
        let seat = seat.started();
        // A typed answer: the brief says how to give it.
        let prompt = match &start.input.schema {
            Some(schema) => format!("{}{}", start.input.prompt, schema::instruction(schema)),
            None => start.input.prompt,
        };
        let hub = self.clone();
        if !start.input.background {
            // On a task of its own, so a caller that drops this future (a
            // timeout, a select!) stops the member as a cancelled caller
            // does: its run still ends, its end heard and its seat given back.
            let caller = cancel.child_token();
            let _stop_when_dropped = caller.clone().drop_guard();
            let task = tokio::spawn(async move {
                let _open = open;
                let member_run = hub.run_member(seat, run, agent, member, prompt, Some(caller));
                let (out, suspended) = member_run.await;
                match (suspended, &journal) {
                    // Suspended, its call goes on with it after a restart.
                    (Some(unread), Some(j)) => hub.keep_unread(j, unread).await,
                    // Its call has its answer: a resume does not wait for it
                    // to come back (noted, not waited for: one lost to a
                    // kill is waited for, as before).
                    (None, Some(j)) => {
                        let _ = j.recorder.note(&AgentRecord::Handed);
                    }
                    (_, None) => {}
                }
                out
            });
            return match task.await {
                Ok(out) => Ok(out),
                // A host callback panicked under it: the caller's panic, as
                // when the member ran on the caller's task.
                Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
                // The runtime is shutting down.
                // Not a stop the parent asked for: nothing answered, so it reads
                // as a failure (an error result), not as a result like any other.
                Err(_) => Ok(SpawnOutcome::new(
                    "(no answer)\n\n[the agent stopped early: its runtime shut down]",
                    0.0,
                )
                .with_ending(Ending::failed("its runtime shut down", None))),
            };
        }
        let text = started_text(&name, agent.model_spec());
        tokio::spawn(async move {
            // Dropped last: the hub is idle only once the answer is handed back.
            let _open = open;
            hub.background(seat, run, agent, member, prompt, journal)
                .await;
        });
        Ok(SpawnOutcome::new(text, 0.0))
    }

    /// A background member's run (a spawn's, or a resume's), then its
    /// answer handed back to its starter, saying first what it did, so a
    /// parent reads that it did not finish before it reads why. Suspended,
    /// it goes on after a restart (`journal`): its answer comes then.
    pub(super) async fn background(
        &self,
        seat: Seat,
        run: Run,
        agent: Agent,
        member: Member,
        prompt: String,
        journal: Option<Journal>,
    ) {
        let (name, parent) = (run.me.name.clone(), run.parent.clone());
        let (out, suspended) = self
            .run_member(seat, run, agent, member, prompt, None)
            .await;
        if let Some(unread) = suspended {
            if let Some(j) = &journal {
                self.keep_unread(j, unread).await;
            }
            return;
        }
        // Noted handed once its starter takes it in (`taken_in`).
        let end = BackgroundEnd::of(&out.ending);
        self.hand_back(&name, &parent, end, &out.text);
    }
}
