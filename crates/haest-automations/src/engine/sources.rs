//! What the engine wakes by itself or listens to: schedules, commands, jobs,
//! sockets, processes, and the start of every poll. Files are in watch.rs.

use super::{Armed, Effect, Engine, Live, Notice, Out, SourceId, What, data, ms, state::capped};
use crate::{
    Watch,
    rule::{Schedule, Trigger},
};
use serde_json::Value;

/// The most missed times of a schedule that are counted.
const MAX_MISSED: u64 = 1000;

/// How often in a row a source fails before the human hears of it.
const TELL_AT: u32 = 3;

pub(super) const MINUTE: u64 = 60 * 1000;

impl Engine {
    /// A line from a command or a job that is [listened to](Effect::Listen).
    pub fn heard(&mut self, now: u64, source: &SourceId, line: &str) -> Vec<Effect> {
        if let Some(armed) = source.owner(&mut self.rules) {
            armed.live[source.trigger].failures = 0;
            armed.stirred(now);
            if armed.hears_lines(source.trigger) {
                let mut event = armed.event(now, source.trigger, Vec::new());
                event.data.insert("type".into(), "line".into());
                event.data.insert("line".into(), capped(line).into());
                event.data.insert("json".into(), parsed(line));
                armed.hear(now, &self.data, event, &mut self.out);
            }
        }
        self.finish(now)
    }

    /// What was [listened to](Effect::Listen) is over. A command that
    /// failed is started again after a pause, and so is a
    /// [watch](Effect::Watch). `end` is the exit code (that of a process
    /// that was only watched is not known: any), or why there is none.
    pub fn ended(&mut self, now: u64, source: &SourceId, end: Result<i32, String>) -> Vec<Effect> {
        if let Some(armed) = source.owner(&mut self.rules) {
            let at = source.trigger;
            armed.live[at].free();
            let (says, again) = match &armed.rule.on.triggers[at] {
                Trigger::Command { heard, .. } => (heard.end, true),
                Trigger::Job { heard, .. } => (heard.end, false),
                Trigger::Process { .. } => (end.is_ok(), true),
                _ => (false, true),
            };
            if says {
                let mut event = armed.event(now, at, Vec::new());
                if let Trigger::Process { pid } = &armed.rule.on.triggers[at] {
                    event.data.insert("pid".into(), (*pid).into());
                } else {
                    let code = end.as_ref().ok().copied();
                    event.data.insert("type".into(), "end".into());
                    event.data.insert("exit_code".into(), code.into());
                }
                armed.hear(now, &self.data, event, &mut self.out);
            }
            if again && end != Ok(0) {
                let error = end.map_or_else(
                    |why| why,
                    |code| format!("the command ended with exit code {code}"),
                );
                armed.source_failed(now, at, error, &mut self.out);
                let pause = backoff(500, armed.live[at].failures, 5 * MINUTE);
                armed.live[at].next = Some(now.saturating_add(pause));
            } else {
                armed.live[at].next = None;
                armed.state.sources[at].over = true;
                armed.dirty = true;
            }
        }
        self.finish(now)
    }

    /// Run what a schedule of `name` has due: once, however many it missed.
    pub(super) fn schedules(&mut self, now: u64, name: &str) {
        let Some(armed) = self.rules.get_mut(name) else {
            return;
        };
        for (at, trigger) in armed.rule.clone().on.triggers.iter().enumerate() {
            let Trigger::Schedule(schedule) = trigger else {
                continue;
            };
            let Some(due) = armed.state.sources[at].next.filter(|next| *next <= now) else {
                continue;
            };
            let (missed, next) = schedule.after(due, now);
            armed.state.sources[at].next = next;
            armed.dirty = true;
            let mut event = armed.event(now, at, Vec::new());
            event.data.insert("scheduled".into(), data::time(due));
            event.data.insert("missed".into(), missed.into());
            armed.hear(now, &self.data, event, &mut self.out);
        }
    }

    /// Ask for the polls that are due, and for the commands that do not run.
    pub(super) fn start_sources(&mut self, now: u64, name: &str) {
        let Some(armed) = self.rules.get_mut(name) else {
            return;
        };
        if armed.state.paused {
            return;
        }
        for at in 0..armed.live.len() {
            if armed.live[at].busy || armed.live[at].next.is_none_or(|next| next > now) {
                continue;
            }
            self.token += 1;
            let source = SourceId {
                rule: name.to_string(),
                trigger: at,
                token: self.token,
            };
            let effect = match &armed.rule.on.triggers[at] {
                Trigger::Poll(poll) => Effect::Poll {
                    source,
                    command: poll.command.clone(),
                },
                Trigger::Command { command, .. } => Effect::Listen {
                    source,
                    command: command.clone(),
                },
                Trigger::Job { id, .. } => Effect::Follow {
                    source,
                    job: id.clone(),
                },
                Trigger::File(trigger) => Effect::Watch {
                    source,
                    watch: Watch::Files(trigger.files.clone()),
                },
                Trigger::Process { pid } => Effect::Watch {
                    source,
                    watch: Watch::Process { pid: *pid },
                },
                Trigger::Socket { path } => Effect::Watch {
                    source,
                    watch: Watch::Socket { path: path.clone() },
                },
                _ => continue,
            };
            armed.live[at].busy = true;
            armed.live[at].token = self.token;
            self.out.then.push(effect);
        }
    }

    /// Say that nothing came from a rule's triggers for as long as it asked,
    /// once until something does.
    pub(super) fn went_quiet(&mut self, now: u64, name: &str) {
        let Some(armed) = self.rules.get_mut(name).filter(|armed| !armed.state.paused) else {
            return;
        };
        for (at, trigger) in armed.rule.clone().on.triggers.iter().enumerate() {
            let Trigger::Quiet { after } = trigger else {
                continue;
            };
            let Some(due) = armed.live[at].next.filter(|next| *next <= now) else {
                continue;
            };
            // The machine slept, and what would have said something with it.
            if now - due > MINUTE {
                armed.stirred(now);
                return;
            }
            armed.live[at].next = None;
            let mut event = armed.event(now, at, Vec::new());
            let length = ms(*after) + (now - due);
            event.data.insert("seconds".into(), (length / 1000).into());
            armed.hear(now, &self.data, event, &mut self.out);
        }
    }

    /// Let go of what has settled.
    pub(super) fn settled(&mut self, now: u64, name: &str) {
        let Some(armed) = self.rules.get_mut(name).filter(|armed| !armed.state.paused) else {
            return;
        };
        let due = (armed.state.settling.as_ref()).is_some_and(|s| armed.release(s) <= now);
        if let Some(settling) = armed.state.settling.take_if(|_| due)
            && let Some(what) = armed.queue(now, settling.event)
        {
            armed.note(now, &mut self.out, what);
        }
    }
}

impl SourceId {
    /// The rule that still waits for this source.
    pub(super) fn owner<'a>(
        &self,
        rules: &'a mut std::collections::BTreeMap<String, Armed>,
    ) -> Option<&'a mut Armed> {
        (rules.get_mut(&self.rule))
            .filter(|armed| (armed.live.get(self.trigger)).is_some_and(|l| l.token == self.token))
    }
}

impl Live {
    /// It does nothing now, and what still comes from it is not wanted.
    pub(super) fn free(&mut self) {
        self.busy = false;
        self.token = 0;
    }
}

impl Armed {
    /// Stop everything that listens for this rule. It starts again at once
    /// when the rule is resumed.
    pub(super) fn unlisten(&mut self, out: &mut Out) {
        for (at, live) in self.live.iter_mut().enumerate().filter(|(_, l)| l.busy) {
            let source = SourceId {
                rule: self.rule.name.clone(),
                trigger: at,
                token: live.token,
            };
            out.then.push(Effect::Unlisten { source });
            live.free();
        }
    }

    fn hears_lines(&self, at: usize) -> bool {
        match &self.rule.on.triggers[at] {
            Trigger::Command { heard, .. } | Trigger::Job { heard, .. } => heard.lines,
            Trigger::Socket { .. } => true,
            _ => false,
        }
    }

    pub(super) fn source_failed(&mut self, now: u64, at: usize, error: String, out: &mut Out) {
        self.live[at].failures += 1;
        if self.live[at].failures == TELL_AT {
            let error = error.clone();
            out.tell(&self.rule.name, Notice::SourceFails { error });
        }
        self.note(now, out, What::SourceFailed { error });
    }
}

impl Schedule {
    /// How many times it missed between `due` and `now`, and when it comes
    /// next.
    fn after(&self, due: u64, now: u64) -> (u64, Option<u64>) {
        match self {
            Self::At(_) => (0, None),
            Self::Every(length) => {
                let length = ms(*length).max(1);
                let missed = (now - due) / length;
                (missed, due.checked_add((missed + 1).saturating_mul(length)))
            }
            Self::Cron(cron, zone) => {
                let (mut missed, mut at) = (0, due);
                while missed < MAX_MISSED
                    && let Some(next) = cron.next_after(at, *zone).filter(|next| *next <= now)
                {
                    (missed, at) = (missed + 1, next);
                }
                (missed, cron.next_after(now, *zone))
            }
        }
    }
}

pub(super) fn parsed(text: &str) -> Value {
    serde_json::from_str(text.trim()).unwrap_or(Value::Null)
}

/// `first`, doubled for each failure after the first, `most` at most.
pub(super) fn backoff(first: u64, failures: u32, most: u64) -> u64 {
    first.saturating_mul(1 << failures.min(20)).min(most)
}
