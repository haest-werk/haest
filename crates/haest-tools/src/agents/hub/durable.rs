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
use crate::agents::{AgentError, AgentRef, SpawnInput, SubagentBudget, members::Status};

/// EXPERIMENTAL: the members [`SubagentHub::suspend_all`] or
/// [`SubagentHub::end_all`] found with their turn not ended, as each left
/// them. A host waits for them (each one's run then records where it
/// stopped) and tells the human.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Halted {
    /// Stopping, for good: stopped then, or before and not ended yet.
    pub stopped: usize,
    /// Suspended: each goes on from its own run at a resume.
    pub suspended: usize,
}

impl Halted {
    /// How many in all.
    pub fn total(&self) -> usize {
        self.stopped + self.suspended
    }
}

/// What an Agent call records of its member (`agent` names which).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "agent", rename_all = "snake_case")]
pub(crate) enum AgentRecord {
    /// The member is about to run: written before it does.
    Started(MemberRecord),
    /// A background member's answer was taken in by its starter (or the
    /// conversation's turn ended): nothing to take on. A foreground
    /// member's: its Agent call has its answer, so it does not come back.
    Handed,
    /// The member was suspended to go on later, with what had reached it
    /// that it had not read: it reads that when it goes on. The last one a
    /// call recorded stands.
    Suspended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unread: Option<String>,
    },
    /// A kind of record a newer haest added, never written here: the call's
    /// other records still read (RS-INT-11). What it says is not known
    /// here; it may say the member is done with, its answer handed back.
    /// So a background member with one is not taken on again
    /// ([`SubagentHub::adopt`]), as that could hand its answer back twice;
    /// its starter is told so instead, owed till taken in as an answer is,
    /// so an answer still owed is never lost without a word. A foreground
    /// member goes on with its call as ever: the call has no result yet,
    /// so the member's answer reaches the model once, as that result.
    #[serde(other, skip_serializing)]
    Newer,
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
    /// The JSON Schema its answer is held to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<serde_json::Value>,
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
            schema: self.schema.clone(),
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
    /// What had reached the member it recorded and it had not read when it
    /// was suspended: steered in when it goes on.
    pub unread: Option<String>,
    /// Cancelled when the call's stop is final
    /// ([`ToolContext::final_stop`]): the member is stopped then, not
    /// suspended, since nothing goes on with its call.
    pub for_good: Option<CancellationToken>,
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
        let (resumed, unread) = started(ctx.resumed_records())
            .map_err(|e| AgentError::Refused(haest_core::error::report(&e)))?;
        Ok(Some(Self {
            run: run.clone(),
            recorder,
            resumed,
            unread,
            for_good: ctx.final_stop().cloned(),
        }))
    }

    /// The member `name`'s own run.
    pub(crate) fn key_for(&self, name: &str) -> RunKey {
        self.run.child(name)
    }
}

/// The member a call recorded it started, if it did, and what it had not
/// read when it was last suspended.
fn started(records: &[ToolRecord]) -> Result<(Option<MemberRecord>, Option<String>), RecordError> {
    let (mut member, mut unread) = (None, None);
    for record in records {
        match record.read()? {
            AgentRecord::Started(m) if member.is_none() => member = Some(m),
            AgentRecord::Suspended { unread: u } => unread = u,
            _ => {}
        }
    }
    Ok((member, unread))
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
    Ok(match started(records)?.0 {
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
    /// What it had not read when it was last suspended.
    unread: Option<String>,
    /// Its call holds a record a newer haest wrote ([`AgentRecord::Newer`]).
    newer: bool,
}

impl Found {
    /// A background member whose answer is owed and that is not taken on
    /// again: a newer haest's record is among its call's
    /// ([`AgentRecord::Newer`]).
    fn left(&self) -> bool {
        self.member.background && !self.handed && self.newer
    }
}

/// What a background member's starter is told when it is not taken on
/// again ([`Found::left`]).
fn not_taken_on(name: &str) -> String {
    format!(
        "[Agent \"{name}\" is not taken on again]\n\nIts records hold one that a newer haest wrote and this one cannot read, so it does not go on: its answer may have been handed back already. If it has not reached you and you still need it, start the agent again."
    )
}

/// Every member `records` started, with whether its answer was handed back.
fn found(records: &[ToolRecord]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    for record in records {
        let of = |f: &&mut Found| f.member.run.effect_key(&f.call_id) == record.key;
        match record.read::<AgentRecord>() {
            Ok(AgentRecord::Started(member)) => found.push(Found {
                call_id: record.call_id.clone(),
                member,
                handed: false,
                unread: None,
                newer: false,
            }),
            Ok(AgentRecord::Handed) => {
                if let Some(f) = found.iter_mut().rev().find(of) {
                    f.handed = true;
                }
            }
            Ok(AgentRecord::Suspended { unread }) => {
                if let Some(f) = found.iter_mut().rev().find(of) {
                    f.unread = unread;
                }
            }
            Ok(AgentRecord::Newer) => {
                if let Some(f) = found.iter_mut().rev().find(of) {
                    f.newer = true;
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
    /// answer was not taken in goes on from its own run, in the
    /// background, under its name, reading first what had reached it that
    /// it had not read: SendMessage and StopAgent reach it, and
    /// its answer goes to its starter, or to main, as any background
    /// answer's does. One whose run had ended hands back the answer it
    /// ended with. One whose call holds a record a newer haest wrote is not
    /// taken on, as that record may say its answer was handed back already:
    /// its starter is told so, once. A foreground member goes on when its
    /// Agent call does, in its resumed turn: an answer for it (from a member
    /// it started) waits for it till then, or till the host says it will not
    /// come back
    /// ([`stop_awaiting`](Self::stop_awaiting): then main gets it). Returns
    /// the names of those taken on.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime: each member runs on a task of its own.
    pub fn adopt(&self, records: &[ToolRecord], store: &RunStoreRef) -> Vec<String> {
        let found = found(records);
        let adopting = |f: &Found| f.member.background && !f.handed && !f.newer;
        {
            let mut members = self.lock_members();
            for f in &found {
                members.remember(&f.member.name);
                // A foreground one comes back when its call goes on: an
                // answer for it waits for it till then (stop_awaiting).
                // One whose call has its answer, or one left, does not
                // come back.
                if !f.handed && !f.left() {
                    members.await_back(&f.member.name);
                }
            }
        }
        for f in found.iter().filter(|f| f.left()) {
            let name = &f.member.name;
            let recorder = Recorder::for_call(store, &f.member.run, &f.call_id);
            self.lock_members().owe(name, recorder);
            self.hand_back(name, &f.member.parent, not_taken_on(name));
        }
        let mut adopted = Vec::new();
        for f in found.into_iter().filter(adopting) {
            let Found {
                call_id,
                member,
                unread,
                ..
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
                unread,
                for_good: None,
            };
            self.lock_members().owe(&name, journal.recorder.clone());
            let hub = self.clone();
            // In flight from now: the hub is not idle until its answer is
            // back (its start holds its own from there).
            let open = Open::begin(&self.0.work);
            tokio::spawn(async move {
                let _open = open;
                let input = member.input();
                let cancel = CancellationToken::new();
                if let Err(e) = hub.start(&from, input, &cancel, Some(journal)).await {
                    let text = format!("[Agent \"{}\" could not go on]\n\n{e}", member.name);
                    hub.hand_back(&member.name, &member.parent, text);
                }
            });
            adopted.push(name);
        }
        adopted
    }

    /// Suspend every running member, to go on later (a host that closes
    /// while its durable turn is not over): each one's run stays unfinished
    /// for [`adopt`](Self::adopt) or its resumed Agent call, and a
    /// background one hands nothing back; what had reached it that it had
    /// not read is recorded, for it to read when it goes on. A member
    /// outside a durable run is stopped, as [`stop_all`](Self::stop_all)
    /// stops it. Returns the members whose turn had not ended: how many it
    /// suspended, and how many are stopping (stopped here, or before and
    /// not ended yet), counted as it went.
    pub fn suspend_all(&self) -> Halted {
        let mut halted = Halted::default();
        for m in self.lock_members().live_mut() {
            match m.status {
                Status::Running if m.durable => {
                    m.suspend();
                    halted.suspended += 1;
                }
                // Outside a durable run, the suspend stops it.
                Status::Running => {
                    m.suspend();
                    halted.stopped += 1;
                }
                Status::Stopped => halted.stopped += 1,
                Status::Done | Status::Suspended => {}
            }
        }
        halted
    }

    /// EXPERIMENTAL: what main took in (a user message's text, as its
    /// loop hands it on: [`LoopEvent::User`](haest_core::LoopEvent::User)).
    /// A durable background member's answer it holds is noted handed now,
    /// so a resume does not hand it back again; until then (a turn suspended
    /// before main read it), a resume hands it back. A host with durable
    /// turns calls it for each of main's user messages; a member's are
    /// heard here already.
    pub fn taken_in(&self, text: &str) {
        let done = self.lock_members().taken_in(text);
        for recorder in done {
            // Noted, not waited for: one lost to a kill is handed back
            // again by the next resume.
            let _ = recorder.note(&AgentRecord::Handed);
        }
    }

    /// EXPERIMENTAL: the members [`adopt`](Self::adopt) took on, and the
    /// ones whose calls go on with them, are as back as they will come (the
    /// turn that held their calls is over): an answer held for a starter
    /// that did not come back goes to main now, and from now on at once.
    pub fn stop_awaiting(&self) {
        let held = self.lock_members().stop_awaiting();
        for text in held {
            self.0.parent.submit_answer(text);
        }
    }

    /// EXPERIMENTAL: the conversation's turn ended and the host stops:
    /// every running member is stopped, as [`stop_all`](Self::stop_all)
    /// does, and every durable background member is done with: noted
    /// handed, its answer read or not, so no resume takes it on again.
    /// Returns the members whose turn had not ended, all stopping (stopped
    /// here, or before and not ended yet), counted as it went.
    pub fn end_all(&self) -> Halted {
        let mut halted = Halted::default();
        let owed = {
            let mut members = self.lock_members();
            for m in members.live_mut() {
                m.stop();
                halted.stopped += usize::from(m.status == Status::Stopped);
            }
            members.owed_none()
        };
        for recorder in owed {
            // Lands with the host's flush before it exits.
            let _ = recorder.note(&AgentRecord::Handed);
        }
        halted
    }

    /// The durable member of `journal` was suspended with `unread` (what
    /// had reached it that it had not read): recorded for it to read when
    /// it goes on, and once that landed, what it holds counts as taken in.
    pub(super) async fn keep_unread(&self, journal: &Journal, unread: Option<String>) {
        let record = AgentRecord::Suspended {
            unread: unread.clone(),
        };
        if journal.recorder.record(&record).await.is_ok()
            && let Some(text) = unread
        {
            self.taken_in(&text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::AgentRecord;

    /// A newer haest's kind of record is never written here: writing one
    /// fails.
    #[test]
    fn a_newer_haests_record_is_never_written() {
        assert!(serde_json::to_value(AgentRecord::Newer).is_err());
    }
}
