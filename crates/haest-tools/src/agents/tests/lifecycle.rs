//! A parent that implements the member hooks: it logs every start and end
//! with how many subagent model calls had gone out by then, may refuse a
//! start, and may run a member on a model, caps or deps of its own.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use haest_core::{
    AgentHooks, Message, SharedDeps,
    caps::ConversationCaps,
    ledger::{Ledger, NoLedgerHooks},
};

use super::script::Roles;
use crate::agents::{
    AgentError, Ending, Left, Member, MemberCaps, MemberEnd, MemberRun, MemberStart, SubagentParent,
};

/// One step of a member's life, with the subagent model calls made before it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Step {
    Start {
        start: MemberStart,
        calls_before: usize,
    },
    End {
        name: String,
        end: MemberEnd,
        calls_before: usize,
    },
}

/// What the parent does at a start.
#[derive(Default)]
pub(super) struct Lifecycle {
    /// Refuse a start whose description contains this.
    pub refuse: Option<&'static str>,
    /// Panic in a start whose description contains this (a host bug).
    pub panic: Option<&'static str>,
    /// Its run panics while the member's agent is built (in its `caps`)
    /// when the start's description contains this (a host bug).
    pub panic_build: Option<&'static str>,
    /// `refuse`, `panic` and `panic_build` look at the start's brief (its
    /// prompt), not its description: a reopen's start, whose brief is the
    /// message.
    pub on_prompt: bool,
    /// The model spec its run names.
    pub model_spec: Option<String>,
    /// The caps its run names.
    pub caps: Option<MemberCaps>,
    /// Run it on deps of its own: hooks that keep its messages, its own ledger.
    pub own_deps: bool,
    /// Run it on deps of its own built afresh: the parent's models and
    /// workspace, and nothing else (no routing key).
    pub fresh_deps: bool,
    /// Where a member that asks for a place of its own works, which it
    /// leaves something in.
    pub place: Option<&'static str>,
    /// Start only once this is notified (the run takes a while to start).
    pub wait: Option<Arc<tokio::sync::Notify>>,
    /// Hear each end only once this is notified (the run takes a while to
    /// close).
    pub end_wait: Option<Arc<tokio::sync::Notify>>,
    pub log: Mutex<Vec<Step>>,
    /// What the own deps' hooks kept, and the own ledger.
    pub kept: Arc<Kept>,
}

#[derive(Default)]
pub(super) struct Kept {
    pub messages: Mutex<Vec<Message>>,
    pub ledger: Mutex<Option<Ledger>>,
}

impl AgentHooks for Kept {
    fn on_message(&self, msg: &Message) {
        self.messages.lock().unwrap().push(msg.clone());
    }
}

impl Lifecycle {
    pub(super) fn steps(&self) -> Vec<Step> {
        self.log.lock().unwrap().clone()
    }

    pub(super) fn starts(&self) -> Vec<MemberStart> {
        let steps = self.steps();
        let starts = steps.into_iter().filter_map(|s| match s {
            Step::Start { start, .. } => Some(start),
            Step::End { .. } => None,
        });
        starts.collect()
    }

    pub(super) fn ends(&self) -> Vec<MemberEnd> {
        let steps = self.steps();
        let ends = steps.into_iter().filter_map(|s| match s {
            Step::End { end, .. } => Some(end),
            Step::Start { .. } => None,
        });
        ends.collect()
    }

    pub(super) async fn start(
        self: &Arc<Self>,
        start: &MemberStart,
        provider: &Arc<Roles>,
        parent: &dyn SubagentParent,
    ) -> Result<Member, AgentError> {
        let calls_before = provider.sub_tools.lock().unwrap().len();
        self.log.lock().unwrap().push(Step::Start {
            start: start.clone(),
            calls_before,
        });
        if let Some(wait) = &self.wait {
            wait.notified().await;
        }
        let looked_at = if self.on_prompt {
            &start.input.prompt
        } else {
            &start.input.description
        };
        if let Some(word) = self.refuse
            && looked_at.contains(word)
        {
            return Err(AgentError::Refused(format!("no {word} here")));
        }
        if let Some(word) = self.panic
            && looked_at.contains(word)
        {
            panic!("a host bug while opening the {word} run");
        }
        let panics = self.panic_build.is_some_and(|w| looked_at.contains(w));
        let deps = self.own_deps.then(|| {
            let ledger = Ledger::new(ConversationCaps::default(), NoLedgerHooks);
            *self.kept.ledger.lock().unwrap() = Some(ledger.clone());
            parent
                .deps()
                .with_hooks(self.kept.clone())
                .with_ledger(ledger)
        });
        let deps = deps.or_else(|| {
            let base = parent.deps();
            let fresh = SharedDeps::new(base.models().clone(), "/p", base.workspace().clone());
            self.fresh_deps.then_some(fresh)
        });
        Ok(Member::new(Watched {
            name: start.name.clone(),
            lifecycle: self.clone(),
            provider: provider.clone(),
            deps,
            panics,
            place: (self.place).filter(|_| start.input.isolation.is_some()),
        }))
    }
}

/// A member's run as the parent keeps it.
struct Watched {
    name: String,
    lifecycle: Arc<Lifecycle>,
    provider: Arc<Roles>,
    deps: Option<SharedDeps>,
    /// Its `caps` panics ([`Lifecycle::panic_build`]).
    panics: bool,
    place: Option<&'static str>,
}

#[async_trait]
impl MemberRun for Watched {
    fn model_spec(&self) -> Option<String> {
        self.lifecycle.model_spec.clone()
    }
    fn caps(&self) -> Option<MemberCaps> {
        assert!(!self.panics, "a host bug while building the run");
        self.lifecycle.caps
    }
    fn deps(&self) -> Option<SharedDeps> {
        self.deps.clone()
    }
    fn cwd(&self) -> Option<PathBuf> {
        self.place.map(PathBuf::from)
    }
    async fn closing(&self, _: &Ending) -> Option<Left> {
        (self.place).map(|place| Left::new(place, format!("[work left in {place}]")))
    }
    async fn end(self: Box<Self>, end: MemberEnd) {
        if let Some(wait) = &self.lifecycle.end_wait {
            wait.notified().await;
        }
        let calls_before = self.provider.sub_tools.lock().unwrap().len();
        self.lifecycle.log.lock().unwrap().push(Step::End {
            name: self.name.clone(),
            end,
            calls_before,
        });
    }
}
