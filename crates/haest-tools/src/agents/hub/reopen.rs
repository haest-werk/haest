//! T46, T144: a message from main (or the person, who counts as main) to a
//! member whose turn ended, however it ended, while `subagent_resumes` is
//! above 0, reopens it: a new turn on its kept history, in the background,
//! under a fresh round of its caps (or the message's budget), its answer
//! handed back to main as a background answer is. A peer's message to it is
//! refused (D95).

use std::{panic::AssertUnwindSafe, sync::Arc};

use futures::FutureExt;
use haest_core::{
    __private::panic_message, Agent, cache::CacheTtl, caps::SubagentBudgets,
    catalog::ModelFactsRef, ledger::Hold,
};
use tokio::sync::Mutex;

use super::{Open, Seat, SubagentHub, member_run::place, post::BackgroundEnd};
use crate::agents::{
    AgentMessage, Ending, MAIN_AGENT, MemberStart, SpawnInput, SubagentBudget, SubagentEvent,
    members::{HistoryCache, Kept, Moment},
    run::Run,
};

/// What a reopen took from the table: the member's run, what it was kept
/// with, the USD its budget holds, and that budget.
pub(super) struct Taken {
    pub run: Run,
    pub kept: Kept,
    pub held: Option<Hold>,
    pub budget: Option<SubagentBudget>,
}

impl SubagentHub {
    /// Reopen the member `taken` names with `message`, and say what to tell
    /// its sender; `open` keeps the hub busy till its answer is back. A
    /// start the host refuses, or that panics, is handed back to main, and
    /// the member is kept again.
    pub(super) fn reopen(&self, message: AgentMessage, taken: Taken, open: Open) -> String {
        let Taken {
            run,
            kept,
            held,
            budget,
        } = taken;
        let input = SpawnInput {
            description: run.description.clone(),
            prompt: format!(
                "{}\n\n[{}; this message starts a new turn, under a fresh round of your caps.]",
                message.from.frame(&message.text),
                kept.last_turn
            ),
            name: Some(run.me.name.clone()),
            model_spec: Some(kept.model_spec.clone()),
            background: true,
            subagent_type: run.subagent_type.clone(),
            omit_context: Some(run.omit_context),
            isolation: None,
            budget,
            schema: None,
        };
        let start = MemberStart {
            name: run.me.name.clone(),
            id: run.id.clone(),
            parent: run.parent.clone(),
            depth: run.me.depth,
            model_spec: kept.model_spec.clone(),
            caps: self.member_caps(budget.as_ref()),
            input,
            cwd: run.cwd.clone(),
        };
        let seat = Seat::reopened(self, kept, held);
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
            hub.reopened(seat, run, start).await;
        });
        said
    }

    /// A reopen's run: the host's start, the member's agent on its kept
    /// history, then its turn and its answer, as a background member's. A
    /// panic in the host's code is caught: main reads why, and a run the
    /// host started hears its end first.
    async fn reopened(&self, seat: Seat, mut run: Run, start: MemberStart) {
        let (_, effort) = self.0.parent.default_model();
        // One kept on disk only: its history is read before anything starts.
        let history = match seat.on_disk() {
            Some(generation) => match self.load(&run.me.name, generation).await {
                Ok(history) => history,
                Err(why) => return self.not_reopened(seat, &run, &why),
            },
            None => seat.history().await,
        };
        let started = self.0.parent.start_member(&start, &run.stop);
        let member = match AssertUnwindSafe(started).catch_unwind().await {
            Ok(Ok(member)) => member,
            Ok(Err(e)) => return self.not_reopened(seat, &run, &e.to_string()),
            Err(p) => {
                let why = panic_message(p.as_ref()).unwrap_or("a panic");
                return self.not_reopened(seat, &run, why);
            }
        };
        let built = self.build_or_end(&run, &start, effort, member, history);
        let (agent, member) = match built.await {
            Ok(built) => built,
            Err(p) => {
                let why = panic_message(p.as_ref()).unwrap_or("a panic");
                return self.not_reopened(seat, &run, why);
            }
        };
        run.cwd = place(&member, &start);
        self.lock_members()
            .attach(&run.me.name, agent.control(), false, run.cwd.clone());
        let prompt = start.input.prompt;
        (self.background(seat.started(), run, agent, member, prompt, None)).await;
    }

    /// A reopen did not start (`why`): the member is kept again as it was,
    /// with what reached it meanwhile, and main reads why.
    fn not_reopened(&self, seat: Seat, run: &Run, why: &str) {
        drop(seat);
        let name = &run.me.name;
        self.hand_back(name, &run.parent, BackgroundEnd::CouldNotBeResumed, why);
    }

    /// A reopen's budget: the message's, fitted as main's; else, while
    /// budgets are on, the caps, held as a spawn's are.
    pub(super) fn reopen_budget(&self, asked: Option<SubagentBudget>) -> Option<SubagentBudget> {
        match asked {
            Some(b) => Some(self.fit_budget(b, true)),
            None => (self.0.caps.budgets != SubagentBudgets::Off).then(|| self.budget_caps()),
        }
    }

    /// Keep `run`'s member to be reopened when its turn ended, however it
    /// did (`ending`), while `subagent_resumes` is above 0, its history as
    /// `agent` ended it, on disk too where the host keeps sidechains; how
    /// many reopens it has left (0: not kept). Never one whose answer is
    /// typed (it would have nowhere to go); its caller does not call this
    /// for one whose durable run goes on later. One reopened as often as one
    /// may be is used up, its history never copied.
    pub(super) async fn keep(&self, run: &Run, agent: Agent, ending: &Ending) -> u32 {
        // Its idle time starts as its turn ends, not once its files are
        // written; its cache's age as its last model call started, not as
        // the answer came back (T154 re-review NS2).
        let deps = self.0.parent.deps();
        let ended = Some(Moment::now(deps.clock()));
        let refreshed = agent.cache_refreshed_ms();
        let cache_used = refreshed.map(|ms| Moment::at(deps.clock(), ms)).or(ended);
        let max = self.0.caps.resumes;
        let on = max > 0 && run.schema.is_none();
        let Some(reopened) = run.reopened.filter(|_| on) else {
            return 0;
        };
        // One let go (a fresh conversation began) is never kept, nor written.
        if !self.lock_members().keeps(&run.me.name) {
            return 0;
        }
        let cache = history_cache(&agent, deps.facts());
        let mut kept = Kept {
            me: run.me.clone(),
            description: run.description.clone(),
            subagent_type: run.subagent_type.clone(),
            omit_context: run.omit_context,
            cwd: run.cwd.clone(),
            model_spec: agent.model_spec().to_string(),
            agent: None,
            persisted: false,
            last_turn: last_turn(ending),
            ended,
            cache_used,
            cache,
            history_tokens: agent.context_tokens(),
            reopened,
            pending: Vec::new(),
            tick: None,
        };
        let (name, meta) = (&run.me.name, kept.meta());
        if reopened >= max {
            self.lock_members().use_up(name);
            // Its meta alone is kept on disk, so a restart still says why
            // it cannot go on; its history is dropped.
            self.persist(name, &meta, None).await;
            return 0;
        }
        // Written before it can be reopened, so no older copy lands later.
        kept.persisted = self.persist(name, &meta, Some(agent.history())).await;
        kept.agent = Some(Arc::new(Mutex::new(agent)));
        let left = self.lock_members().keep(kept, max);
        if left > 0 {
            self.keep_warm(name);
        }
        left
    }

    /// What its starter reads below a kept member's answer (`left`
    /// reopens): main, how to continue it, and under
    /// `subagent_budgets = main` that SendMessage's budget may raise its
    /// caps; a subagent, that main can reopen it (only main may).
    /// Only for a turn that stopped early (a cap, an error, a stop): a
    /// normal answer says nothing, the Agent tool's description already
    /// says that an ended subagent can be continued (T144 F10).
    pub(super) fn reopen_note(&self, run: &Run, left: u32, ending: &Ending) -> String {
        if left == 0 || matches!(ending, Ending::Answered) {
            return String::new();
        }
        let name = &run.me.name;
        if run.parent != MAIN_AGENT {
            return format!(
                "\n\n[\"{name}\" ended; main can resume it as a new turn on its history (resumes left: {left}).]"
            );
        }
        let raise = if self.0.caps.budgets == SubagentBudgets::Main {
            " SendMessage's budget may give it more than its caps."
        } else {
            ""
        };
        format!(
            "\n\n[\"{name}\" can be resumed: a SendMessage to it starts a new turn on its history, under a fresh round of its caps (resumes left: {left}); its answer arrives as a message.{raise}]"
        )
    }
}

/// Whether the model `spec` has a prompt cache that makes a cold resume cost
/// more (T148): not when its price says a cache read is no cheaper than
/// uncached input. A model with no price (or no row) is taken as cached: that
/// is what haest knows of it. The one rule for a member that ended here and
/// for one restored from disk (sidechain.rs).
pub(super) fn caches(facts: &ModelFactsRef, spec: &str) -> bool {
    (facts.pricing(spec)).is_none_or(|price| price.cached_input < price.input)
}

/// What `agent`'s prompt cache holds of its history as its turn ended
/// (T154): nothing when its model has no cache to lose ([`caches`]) or it
/// made no model call; else its history, for as long as its last call's plan
/// cached it ([`CachePlan::history_ttl`](haest_core::cache::CachePlan::history_ttl)), none when the plan cached no
/// message. A provider that caches by itself
/// ([`Provider::caches_by_itself`](haest_core::Provider::caches_by_itself))
/// holds it for its own five minutes, whatever the plan placed.
fn history_cache(agent: &Agent, facts: &ModelFactsRef) -> HistoryCache {
    let spec = agent.model_spec();
    let Some(plan) = agent.last_cache_plan().filter(|_| caches(facts, spec)) else {
        return HistoryCache::Nothing;
    };
    let models = agent.deps().shared().models();
    let by_itself = (models.resolve(spec)).is_ok_and(|m| m.provider().caches_by_itself(m.model()));
    let ttl = if by_itself {
        Some(CacheTtl::FiveMinutes)
    } else {
        plan.history_ttl()
    };
    ttl.map_or(HistoryCache::Nothing, |ttl| {
        HistoryCache::For(ttl.lifetime())
    })
}

/// How a member's last turn ended, as its next turn is told.
pub(super) fn last_turn(ending: &Ending) -> String {
    match ending {
        Ending::Answered => "Your last turn ended with your answer".into(),
        Ending::Stopped | Ending::Suspended => "Your last turn was stopped".into(),
        Ending::CallerCancelled => {
            "Your last turn was cancelled with the turn that started it".into()
        }
        Ending::Capped { why, .. } => format!("Your last turn stopped at a cap ({why})"),
        Ending::Failed { why, .. } => format!("Your last turn failed ({why})"),
        Ending::Crashed(why) => format!("Your last turn crashed ({why})"),
    }
}
