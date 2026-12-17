//! Loops (PLAN D106): a prompt that runs again on an interval (`/loop 5m
//! check the deploy`), or self-paced, where the model asks for its next run
//! with `ScheduleWakeup` before it ends its turn. [`LoopHub`] holds them for
//! the conversation's life (in memory, gone with the process) and fires a
//! due one into the inbox, between turns only, as Claude Code fires its
//! jobs only while the session is idle: its turn then counts against
//! `max_agent_turns` as any turn nobody typed.
//!
//! The rest of the loop is elsewhere: `/loop` (command.rs), the
//! `ScheduleWakeup` tool (wakeup.rs), the `loop` skill (skill.rs), what the
//! model reads (text.rs), the idle tick that fires them (session.rs), and
//! the one check at a self-paced loop's turn end (hooks/before_call.rs).

mod command;
mod interval;
mod skill;
mod text;
mod wakeup;

use std::sync::{Arc, Mutex, MutexGuard};

use haest_core::deps::ClockRef;
use haest_tools::Inbox;

pub(crate) use self::{command::loop_command, skill::loop_skill, wakeup::ScheduleWakeupTool};
use crate::inbox::InboxSender;

/// How long a loop lives: it runs one last time at its first run due after
/// this, then ends (Claude Code's recurring jobs: 7 days).
pub(crate) const LOOP_LIFE_MS: u64 = LOOP_LIFE_DAYS * 24 * 60 * 60 * 1000;

/// [`LOOP_LIFE_MS`] in days, as the texts say it.
pub(crate) const LOOP_LIFE_DAYS: u64 = 7;

/// The most loops a conversation holds at once.
pub(crate) const MAX_LOOPS: usize = 20;

/// How a loop's next run is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Every so many milliseconds, from when it was started.
    Every(u64),
    /// When the model asks (`ScheduleWakeup`); at most one such loop.
    SelfPaced,
}

/// One loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoopTask {
    /// `loop-<n>`, what `/loop stop` takes.
    pub(crate) id: String,
    /// What each run sends the model.
    pub(crate) prompt: String,
    pub(crate) pace: Pace,
    /// When its life ends ([`LOOP_LIFE_MS`] after it started), ms since the epoch.
    pub(crate) expires: u64,
    /// Its next run, ms since the epoch; None while a self-paced loop waits
    /// for the model to schedule one.
    pub(crate) next: Option<u64>,
    /// How many runs it made, the first one included.
    pub(crate) runs: u32,
    /// The turn end that found it unscheduled reminded the model once.
    reminded: bool,
    /// A run of it went into the inbox and no turn of main's took it in
    /// yet: a fixed loop's next slot is skipped, so its runs never pile up
    /// unread (the gate holds them for the human, a prompt that does not
    /// give way).
    unread: bool,
}

/// What a turn's end makes of a self-paced loop ([`LoopHub::at_turn_end`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnEnd {
    /// Nothing to say: no self-paced loop waits on this turn.
    Pass,
    /// Unscheduled at this end: the model is reminded once, the turn goes on.
    Remind(String),
    /// Still unscheduled after the reminder: the loop ended.
    Ended(LoopTask),
}

/// The conversation's loops: a cheap `Clone` whose clones are the one hub.
/// Main's hooks, its `ScheduleWakeup` and the runtime hold it; a subagent
/// never does.
#[derive(Clone)]
pub(crate) struct LoopHub {
    state: Arc<Mutex<State>>,
    clock: ClockRef,
    #[cfg_attr(
        not(any(feature = "session", test)),
        expect(dead_code, reason = "only a session's idle tick fires the loops")
    )]
    inbox: InboxSender,
}

#[derive(Default)]
struct State {
    tasks: Vec<LoopTask>,
    /// The number of the last id handed out.
    last_id: u32,
}

impl State {
    /// A new loop on `prompt` from `now`, its first run counted.
    fn add(&mut self, now: u64, prompt: &str, pace: Pace) -> Result<&mut LoopTask, TooMany> {
        if self.tasks.len() >= MAX_LOOPS {
            return Err(TooMany);
        }
        self.last_id += 1;
        self.tasks.push(LoopTask {
            id: format!("loop-{}", self.last_id),
            prompt: prompt.to_string(),
            pace,
            expires: now.saturating_add(LOOP_LIFE_MS),
            next: match pace {
                Pace::Every(every) => Some(now.saturating_add(every)),
                Pace::SelfPaced => None,
            },
            runs: 1,
            reminded: false,
            unread: false,
        });
        Ok(self.tasks.last_mut().expect("just pushed"))
    }
}

/// Only this file's code runs under the lock (never the inbox, never the
/// UI), so a poisoned one is a bug here.
fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().expect("the loop hub's lock poisoned")
}

/// Why a loop could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TooMany;

impl LoopHub {
    /// No loops yet; `clock` tells their times, a run goes into `inbox`.
    pub(crate) fn new(clock: ClockRef, inbox: InboxSender) -> Self {
        Self {
            state: Arc::default(),
            clock,
            inbox,
        }
    }

    pub(crate) fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// A new loop on `prompt`: its first run is the caller's to make now
    /// (counted here), the next as `pace` says. A self-paced one replaces
    /// the one there was, returned second.
    pub(crate) fn start(
        &self,
        prompt: &str,
        pace: Pace,
    ) -> Result<(LoopTask, Option<LoopTask>), TooMany> {
        let now = self.now();
        let mut s = held(&self.state);
        let replaced = match pace {
            Pace::SelfPaced => take_self_paced(&mut s.tasks),
            Pace::Every(_) => None,
        };
        // A replaced loop made room, so only a fixed one can find none.
        s.add(now, prompt, pace)
            .map(|task| (task.clone(), replaced))
    }

    /// The self-paced loop's next run, `delay_ms` from now, on `prompt`
    /// (None keeps its prompt). With no self-paced loop, one starts here:
    /// the run that asked is its first. The loop as it stands now, and
    /// whether it was started here.
    pub(crate) fn wake_in(
        &self,
        delay_ms: u64,
        prompt: Option<&str>,
    ) -> Result<(LoopTask, bool), TooMany> {
        let now = self.now();
        let mut s = held(&self.state);
        let at = s.tasks.iter().position(|t| t.pace == Pace::SelfPaced);
        let started = at.is_none();
        let task = match at {
            Some(at) => &mut s.tasks[at],
            None => s.add(now, prompt.unwrap_or_default(), Pace::SelfPaced)?,
        };
        if let Some(prompt) = prompt {
            task.prompt = prompt.to_string();
        }
        task.next = Some(now.saturating_add(delay_ms));
        task.reminded = false;
        Ok((task.clone(), started))
    }

    /// Whether a self-paced loop runs.
    pub(crate) fn self_paced(&self) -> bool {
        held(&self.state)
            .tasks
            .iter()
            .any(|t| t.pace == Pace::SelfPaced)
    }

    /// End the self-paced loop, if there is one.
    pub(crate) fn stop_self_paced(&self) -> Option<LoopTask> {
        take_self_paced(&mut held(&self.state).tasks)
    }

    /// End the loop `id`.
    pub(crate) fn stop(&self, id: &str) -> Option<LoopTask> {
        let tasks = &mut held(&self.state).tasks;
        let at = tasks.iter().position(|t| t.id == id)?;
        Some(tasks.remove(at))
    }

    /// End every loop: how many there were.
    pub(crate) fn stop_all(&self) -> usize {
        std::mem::take(&mut held(&self.state).tasks).len()
    }

    /// Every loop, oldest first.
    pub(crate) fn list(&self) -> Vec<LoopTask> {
        held(&self.state).tasks.clone()
    }

    /// Whether a loop will run again by itself: a fixed one, or a self-paced
    /// one whose next run is scheduled. The conversation can then still be
    /// woken, so a text reply is no real end (no quiet nudge), and a host
    /// that settles when idle (`-p`) waits.
    pub(crate) fn armed(&self) -> bool {
        held(&self.state).tasks.iter().any(|t| t.next.is_some())
    }

    /// A turn of main's is over, however it ended (an answer, an error,
    /// the human's stop, a cap): every run waiting went into it, so none is
    /// unread now.
    pub(crate) fn turn_over(&self) {
        for t in &mut held(&self.state).tasks {
            t.unread = false;
        }
    }

    /// A turn of main's ends on its own (not wound down): a self-paced loop
    /// nothing schedules is reminded once, then ended.
    pub(crate) fn at_turn_end(&self) -> TurnEnd {
        let mut s = held(&self.state);
        let Some(at) = (s.tasks.iter()).position(|t| t.pace == Pace::SelfPaced && t.next.is_none())
        else {
            return TurnEnd::Pass;
        };
        let task = &mut s.tasks[at];
        if task.reminded {
            return TurnEnd::Ended(s.tasks.remove(at));
        }
        task.reminded = true;
        TurnEnd::Remind(text::reminder(task))
    }
}

/// Firing: a session's idle tick asks when and fires (session.rs).
#[cfg(any(feature = "session", test))]
impl LoopHub {
    /// Milliseconds from now to the next run, 0 when one is due; None when
    /// nothing is scheduled.
    pub(crate) fn next_due_in(&self) -> Option<u64> {
        let next = held(&self.state)
            .tasks
            .iter()
            .filter_map(|t| t.next)
            .min()?;
        Some(next.saturating_sub(self.now()))
    }

    /// Every run that is due goes into the inbox, between turns. A fixed
    /// loop's next run is its first time slot after now (a slot missed
    /// while a turn ran is not made up), and a slot that comes while its
    /// last run is unread is skipped; a self-paced one waits for the model
    /// again. A loop past its life runs this once more, and ends.
    pub(crate) fn fire_due(&self) {
        for text in self.take_due() {
            self.inbox.submit(text);
        }
    }

    /// [`fire_due`](Self::fire_due)'s runs, as the model reads them.
    fn take_due(&self) -> Vec<String> {
        let now = self.now();
        let mut s = held(&self.state);
        let mut runs = Vec::new();
        s.tasks.retain_mut(|t| {
            let Some(next) = t.next.filter(|n| *n <= now) else {
                return true;
            };
            let last = now >= t.expires;
            if let Pace::Every(every) = t.pace {
                let behind = now.saturating_sub(next) / every.max(1) + 1;
                t.next = Some(next.saturating_add(behind.saturating_mul(every)));
                if t.unread && !last {
                    return true;
                }
            } else {
                t.next = None;
            }
            t.runs += 1;
            t.unread = true;
            runs.push(text::run(t, now, last));
            !last
        });
        runs
    }
}

/// Take the self-paced loop out of `tasks`.
fn take_self_paced(tasks: &mut Vec<LoopTask>) -> Option<LoopTask> {
    let at = tasks.iter().position(|t| t.pace == Pace::SelfPaced)?;
    Some(tasks.remove(at))
}

#[cfg(test)]
mod tests;
