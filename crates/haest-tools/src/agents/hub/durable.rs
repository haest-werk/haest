//! EXPERIMENTAL: durable members. A member spawned in a durable run
//! ([`haest_core::run`]) keeps its own run in the run's store, under its
//! turn's key and its name ([`RunKey::child`]), and its Agent call records
//! it before it runs. A resumed call goes on with that run
//! ([`ResumeCall::Lookup`]); a background member cut off by a stop is taken
//! on again by [`SubagentHub::adopt`].

use std::time::Duration;

use haest_core::{
    run::{RecordError, Recorder, RunKey, RunStoreRef, ToolRecord},
    tool::{ResumeCall, ToolContext, ToolOutput},
};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::{Open, SubagentHub};
use crate::agents::{AgentError, AgentRef, SpawnInput, SubagentBudget};

/// What an Agent call records of its member (`agent` names which).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "agent", rename_all = "snake_case")]
pub(crate) enum AgentRecord {
    /// The member is about to run: written before it does.
    Started(MemberRecord),
    /// A background member's answer was handed back: nothing to take on.
    Handed,
}

/// A member as its Agent call recorded it: enough to run it again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MemberRecord {
    /// Its address.
    pub name: String,
    /// Its own run: the call's run's key with its name.
    pub key: RunKey,
    /// The run its Agent call is in.
    pub run: RunKey,
    /// The agent that started it.
    pub parent: String,
    /// How deep it runs (a subagent of main is 1).
    pub depth: u32,
    /// The model spec it runs on.
    pub model_spec: String,
    /// The call, as the hub took it.
    pub description: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Budget>,
    #[serde(default)]
    pub background: bool,
}

/// A [`SubagentBudget`] as a record holds it.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct Budget {
    usd: f64,
    ms: u64,
}

impl MemberRecord {
    /// The call that started it, as the hub runs it again.
    pub(crate) fn input(&self) -> SpawnInput {
        let budget = self.budget.map(|b| SubagentBudget {
            usd: b.usd,
            time: Duration::from_millis(b.ms),
        });
        SpawnInput {
            description: self.description.clone(),
            prompt: self.prompt.clone(),
            name: Some(self.name.clone()),
            model_spec: Some(self.model_spec.clone()),
            background: self.background,
            subagent_type: self.subagent_type.clone(),
            budget,
        }
    }
}

/// The budget `input` holds, as a record keeps it.
pub(crate) fn budget_of(input: &SpawnInput) -> Option<Budget> {
    input.budget.map(|b| Budget {
        usd: b.usd,
        ms: u64::try_from(b.time.as_millis()).unwrap_or(u64::MAX),
    })
}

/// What makes a spawn durable: the run its Agent call is in, the call's
/// recorder, and, when the call runs again after a stop, the member it
/// recorded.
#[derive(Debug, Clone)]
pub(crate) struct Journal {
    pub run: RunKey,
    pub recorder: Recorder,
    pub resumed: Option<MemberRecord>,
}

impl Journal {
    /// The call's journal: None outside a durable run (no run key, or no
    /// call id to record under).
    ///
    /// # Errors
    ///
    /// A record of the call the hub cannot read.
    pub(crate) fn of(ctx: &ToolContext) -> Result<Option<Self>, AgentError> {
        let recorder = ctx.recorder();
        let (Some(run), true) = (ctx.run_key(), recorder.is_on()) else {
            return Ok(None);
        };
        let resumed = started(ctx.resumed_records())
            .map_err(|e| AgentError::Refused(haest_core::error::report(&e)))?;
        Ok(Some(Self {
            run: run.clone(),
            recorder,
            resumed,
        }))
    }

    /// The member `name`'s own run.
    pub(crate) fn key_for(&self, name: &str) -> RunKey {
        self.run.child(name)
    }
}

/// The member a call recorded it started, if it did.
fn started(records: &[ToolRecord]) -> Result<Option<MemberRecord>, RecordError> {
    for record in records {
        if let AgentRecord::Started(m) = record.read()? {
            return Ok(Some(m));
        }
    }
    Ok(None)
}

/// What a background spawn's call answers: the member started.
pub(crate) fn started_text(name: &str, model_spec: &str) -> String {
    format!(
        "Started agent \"{name}\" ({model_spec}) in the background. Its answer will arrive as a message; SendMessage reaches it while it runs."
    )
}

/// What a resumed run does with an Agent call that may have run: one that
/// started a member in the foreground runs again and goes on with the
/// member's run ([`ResumeCall::Lookup`]); one that started it in the
/// background is answered as it was (the member is taken on by
/// [`SubagentHub::adopt`]); one that recorded nothing is reported.
pub(crate) fn on_resume(records: &[ToolRecord]) -> Result<ResumeCall, RecordError> {
    Ok(match started(records)? {
        Some(m) if m.background => {
            ResumeCall::Answer(ToolOutput::text(started_text(&m.name, &m.model_spec)))
        }
        Some(_) => ResumeCall::Lookup,
        None => ResumeCall::Report,
    })
}

/// One member a run's records hold, with the call that started it.
struct Found {
    call_id: String,
    member: MemberRecord,
    handed: bool,
}

/// Every member `records` started, with whether its answer was handed back.
fn found(records: &[ToolRecord]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for record in records {
        match record.read::<AgentRecord>() {
            Ok(AgentRecord::Started(member)) => found.push(Found {
                call_id: record.call_id.clone(),
                member,
                handed: false,
            }),
            Ok(AgentRecord::Handed) => {
                let of = |f: &&mut Found| f.member.run.effect_key(&f.call_id) == record.key;
                if let Some(f) = found.iter_mut().rev().find(of) {
                    f.handed = true;
                }
            }
            // Another tool's record.
            Err(_) => {}
        }
    }
    found
}

impl SubagentHub {
    /// EXPERIMENTAL: take on what a durable run's members left when its
    /// process stopped, from the tool records of every run of the
    /// conversation (haest-durable's `SessionRunStore::tool_records`), kept
    /// in `store`.
    ///
    /// Every name a member had is taken, so a new member never gets one (a
    /// message for it never reaches a newcomer). Each background member whose
    /// answer was not handed back goes on from its own run, in the
    /// background, under its name: SendMessage and StopAgent reach it, and
    /// its answer goes to its starter, or to main, as any background
    /// answer's does. One whose run had ended hands back the answer it
    /// ended with. A foreground member goes on when its Agent call does, in
    /// its resumed turn. Returns the names of those taken on.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime: each member runs on a task of its own.
    pub fn adopt(&self, records: &[ToolRecord], store: &RunStoreRef) -> Vec<String> {
        let found = found(records);
        {
            let mut members = self.lock_members();
            for f in &found {
                members.remember(&f.member.name);
            }
        }
        let mut adopted = Vec::new();
        for f in found
            .into_iter()
            .filter(|f| f.member.background && !f.handed)
        {
            let Found {
                call_id, member, ..
            } = f;
            let name = member.name.clone();
            let from = AgentRef {
                name: member.parent.clone(),
                depth: member.depth.saturating_sub(1),
            };
            let journal = Journal {
                run: member.run.clone(),
                recorder: Recorder::for_call(store, &member.run, &call_id),
                resumed: Some(member.clone()),
            };
            let hub = self.clone();
            // In flight from now: the hub is not idle until its answer is
            // back (its start holds its own from there).
            let open = Open::begin(&self.0.work);
            tokio::spawn(async move {
                let _open = open;
                let input = member.input();
                let cancel = CancellationToken::new();
                if let Err(e) = hub
                    .start(&from, input, &cancel, Some(journal.clone()))
                    .await
                {
                    let text = format!("[Agent \"{}\" could not go on]\n\n{e}", member.name);
                    hub.hand_back(&member.parent, text);
                    let _ = journal.recorder.note(&AgentRecord::Handed);
                }
            });
            adopted.push(name);
        }
        adopted
    }

    /// Suspend every running member, to go on later (a host that closes
    /// while its durable turn is not over): each one's run stays unfinished
    /// for [`adopt`](Self::adopt) or its resumed Agent call, and a
    /// background one hands nothing back. A member outside a durable run
    /// is stopped, as [`stop_all`](Self::stop_all) stops it.
    pub fn suspend_all(&self) {
        let mut members = self.lock_members();
        let names: Vec<String> = members.running().map(|m| m.me.name.clone()).collect();
        for name in names {
            if let Some(m) = members.get_mut(&name) {
                m.suspend();
            }
        }
    }
}
