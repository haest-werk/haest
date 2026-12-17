//! Loops (PLAN D106, D107): a prompt that runs again on an interval
//! (`/loop 5m check the deploy`), on a cron expression's matches
//! (`CronCreate`), or self-paced, where the model asks for its next run with
//! `ScheduleWakeup` before it ends its turn. [`LoopHub`] holds them for the
//! conversation's life and fires a due one into the inbox, between turns
//! only, as Claude Code fires its jobs only while the session is idle: its
//! turn then counts against `max_agent_turns` as any turn nobody typed.
//! With durable turns on, every loop is also kept in the session file
//! (record.rs), and a resume brings them back; with them off, a loop lives
//! in memory and goes with the process. At a resume (D107), a loop that
//! missed runs while no process ran makes ONE late run at the first idle
//! tick (its past `next` is kept, so the tick finds it due), then its next
//! slot after now, which can follow right behind. A missed one-shot is ended
//! unrun and handed to the model to ask the human. A loop whose life ended
//! meanwhile makes its last run. Under print mode every loop comes back
//! dormant.
//!
//! The rest of the loop is elsewhere: `/loop` (command.rs), the
//! `ScheduleWakeup` tool (wakeup.rs), the Cron tools (cron_tools.rs) and
//! their expressions (cron.rs), the `loop` skill (skill.rs), what the model
//! reads (text.rs), the idle tick that fires them (session.rs), and the one
//! check at a self-paced loop's turn end (hooks/before_call.rs).

mod command;
mod cron;
mod cron_tools;
mod interval;
mod record;
mod skill;
mod text;
mod wakeup;

use std::sync::{Arc, Mutex, MutexGuard};

use haest_core::{
    deps::ClockRef,
    run::{RunStoreRef, ToolRecord},
};
use haest_tools::Inbox;

use self::record::Records;
pub(crate) use self::{
    command::loop_command,
    cron::Cron,
    cron_tools::{CronCreateTool, CronDeleteTool, CronListTool},
    skill::loop_skill,
    wakeup::ScheduleWakeupTool,
};
use crate::inbox::InboxSender;

/// How long a loop lives: it runs one last time at its first run due after
/// this, then ends (Claude Code's recurring jobs: 7 days).
pub(crate) const LOOP_LIFE_MS: u64 = LOOP_LIFE_DAYS * 24 * 60 * 60 * 1000;

/// [`LOOP_LIFE_MS`] in days, as the texts say it.
pub(crate) const LOOP_LIFE_DAYS: u64 = 7;

/// The most loops a conversation holds at once.
pub(crate) const MAX_LOOPS: usize = 20;

/// The shortest interval a fixed loop runs on (`/loop` rounds up to it).
pub(crate) const MIN_EVERY_MS: u64 = 60_000;

/// How `/loop` paces a loop it starts ([`LoopHub::start`]): a cron loop
/// comes from `CronCreate` alone ([`LoopHub::schedule`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cadence {
    /// Every so many milliseconds.
    Every(u64),
    /// When the model asks.
    SelfPaced,
}

/// How a loop's next run is decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Every so many milliseconds, from when it was started.
    Every(u64),
    /// When the model asks (`ScheduleWakeup`); at most one such loop.
    SelfPaced,
    /// At the matches of a cron expression, on the local wall clock; at its
    /// next match only, then it ends, when not `recurring`.
    Cron { cron: Cron, recurring: bool },
}

impl Pace {
    /// It runs once, then ends: a one-shot cron loop.
    fn once(&self) -> bool {
        matches!(
            self,
            Self::Cron {
                recurring: false,
                ..
            }
        )
    }
}

/// One loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoopTask {
    /// `loop-<n>`, what `/loop stop` and `CronDelete` take.
    pub(crate) id: String,
    /// What each run sends the model.
    pub(crate) prompt: String,
    pub(crate) pace: Pace,
    /// When its life ends ([`LOOP_LIFE_MS`] after it started), ms since the
    /// epoch; never for a one-shot loop, which ends with its run.
    pub(crate) expires: u64,
    /// Its next run, ms since the epoch; None while a self-paced loop waits
    /// for the model to schedule one.
    pub(crate) next: Option<u64>,
    /// How many runs it made: `/loop`'s first run included, none yet for a
    /// cron loop just created.
    pub(crate) runs: u32,
    /// The turn end that found it unscheduled reminded the model once.
    reminded: bool,
    /// A run of it went into the inbox and no turn of main's took it in
    /// yet: a fixed loop's next slot is skipped, so its runs never pile up
    /// unread (the gate holds them for the human, a prompt that does not
    /// give way).
    unread: bool,
    /// Brought back by a resume in a host that settles when idle (`-p`):
    /// listed and ended as any loop, never run, and never keeping the host
    /// waiting (Claude Code's `-p --resume` runs no job either). A resume
    /// without `-p` runs it.
    dormant: bool,
}

impl LoopTask {
    /// It runs again by itself: its next run is set, and it is not dormant.
    fn scheduled(&self) -> bool {
        self.next.is_some() && !self.dormant
    }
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

/// The wall clock a cron expression is read on.
#[derive(Debug, Clone, Copy)]
enum Zone {
    /// The machine's time zone, daylight saving included.
    Local,
    /// A fixed offset, so a test reads the same anywhere.
    #[cfg(test)]
    Fixed(chrono::FixedOffset),
}

impl Zone {
    fn next(self, cron: &Cron, after: u64) -> Option<u64> {
        match self {
            Self::Local => cron.next_after(after, &chrono::Local),
            #[cfg(test)]
            Self::Fixed(zone) => cron.next_after(after, &zone),
        }
    }
}

/// The conversation's loops: a cheap `Clone` whose clones are the one hub.
/// Main's hooks, its `ScheduleWakeup` and Cron tools and the runtime hold
/// it; a subagent never does.
#[derive(Clone)]
pub(crate) struct LoopHub {
    state: Arc<Mutex<State>>,
    clock: ClockRef,
    zone: Zone,
    /// Where each loop is kept, with durable turns on.
    records: Option<Records>,
    inbox: InboxSender,
}

#[derive(Default)]
struct State {
    tasks: Vec<LoopTask>,
    /// The number of the last id handed out.
    last_id: u32,
}

impl State {
    /// A new loop on `prompt` from `now`, its next run at `next`, having
    /// made `runs` already.
    fn add(
        &mut self,
        now: u64,
        prompt: &str,
        pace: Pace,
        next: Option<u64>,
        runs: u32,
    ) -> Result<&mut LoopTask, TooMany> {
        if self.tasks.len() >= MAX_LOOPS {
            return Err(TooMany);
        }
        // A resumed file's ids can be anything up to u32::MAX.
        self.last_id = self.last_id.checked_add(1).ok_or(TooMany)?;
        let expires = if pace.once() {
            u64::MAX
        } else {
            now.saturating_add(LOOP_LIFE_MS)
        };
        self.tasks.push(LoopTask {
            id: format!("loop-{}", self.last_id),
            prompt: prompt.to_string(),
            pace,
            expires,
            next,
            runs,
            reminded: false,
            unread: false,
            dormant: false,
        });
        Ok(self.tasks.last_mut().expect("just pushed"))
    }
}

/// Only this file's code runs under the lock (never the inbox, never the
/// UI; a record is queued for the session file's writer, never awaited),
/// so a poisoned one is a bug here.
fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().expect("the loop hub's lock poisoned")
}

/// Why a loop could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TooMany;

/// Why `CronCreate` started no loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CronRefused {
    /// [`MAX_LOOPS`] run already.
    TooMany,
    /// The expression matches no minute ahead (`0 0 30 2 *`).
    NeverRuns,
}

/// Whether a resume runs the loops it brings back ([`LoopHub::restore`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resumed {
    /// They go on: a run missed meanwhile is made once, a missed one-shot
    /// is put to the model.
    Running,
    /// A host that settles when idle (`-p`): they are kept, listed and
    /// ended as any loop, and none runs.
    Dormant,
}

/// What a resume brought back ([`LoopHub::restore`]).
#[derive(Debug, Default)]
pub(crate) struct Restored {
    /// The loops that go on (or lie dormant), each as it stood.
    pub(crate) going_on: Vec<LoopTask>,
    /// The one-shot loops whose run came while nothing ran: ended, and
    /// handed to the model to ask the human about.
    pub(crate) missed: Vec<LoopTask>,
    /// Loops whose records do not read as a loop (a newer haest's, a
    /// hand-edited file): skipped.
    pub(crate) unreadable: usize,
    /// Loops past the cap ([`MAX_LOOPS`]): skipped.
    pub(crate) over_cap: usize,
}

impl LoopHub {
    /// No loops yet; `clock` tells their times, a run goes into `inbox`.
    pub(crate) fn new(clock: ClockRef, inbox: InboxSender) -> Self {
        Self {
            state: Arc::default(),
            clock,
            zone: Zone::Local,
            records: None,
            inbox,
        }
    }

    /// Every loop kept in `store` (the conversation's session file, durable
    /// turns on) from now on: as it starts, as each run changes it, and as
    /// it ends.
    pub(crate) fn with_records(mut self, store: RunStoreRef) -> Self {
        self.records = Some(Records::new(store));
        self
    }

    /// Cron expressions read on `zone`'s wall clock, not the machine's.
    #[cfg(test)]
    fn with_zone(mut self, zone: chrono::FixedOffset) -> Self {
        self.zone = Zone::Fixed(zone);
        self
    }

    pub(crate) fn now(&self) -> u64 {
        self.clock.now_ms()
    }

    /// Whether a loop started now is kept in the session file.
    pub(crate) fn durable(&self) -> bool {
        self.records.is_some()
    }

    /// `task` as it stands, kept; its prompt too when `new_prompt` (it
    /// started, or its prompt changed): a record without one keeps the
    /// last.
    fn kept(&self, task: &LoopTask, new_prompt: bool) {
        if let Some(records) = &self.records {
            records.kept(task, new_prompt);
        }
    }

    fn ended(&self, task: &LoopTask) {
        if let Some(records) = &self.records {
            records.ended(&task.id);
        }
    }

    /// A new loop on `prompt` (`/loop`): its first run is the caller's to
    /// make now (counted here), the next as `cadence` says. A self-paced
    /// one replaces the one there was, returned second.
    pub(crate) fn start(
        &self,
        prompt: &str,
        cadence: Cadence,
    ) -> Result<(LoopTask, Option<LoopTask>), TooMany> {
        let now = self.now();
        let mut s = held(&self.state);
        let (pace, next, replaced) = match cadence {
            Cadence::Every(every) => {
                let every = every.max(MIN_EVERY_MS);
                (Pace::Every(every), Some(now.saturating_add(every)), None)
            }
            Cadence::SelfPaced => (Pace::SelfPaced, None, take_self_paced(&mut s.tasks)),
        };
        if let Some(old) = &replaced {
            self.ended(old);
        }
        // A replaced loop made room, so only a fixed one can find none.
        let task = s.add(now, prompt, pace, next, 1)?.clone();
        self.kept(&task, true);
        Ok((task, replaced))
    }

    /// A new cron loop on `prompt` (`CronCreate`): it runs first at the
    /// expression's next match, nothing now.
    pub(crate) fn schedule(
        &self,
        prompt: &str,
        cron: Cron,
        recurring: bool,
    ) -> Result<LoopTask, CronRefused> {
        let now = self.now();
        let next = self.zone.next(&cron, now).ok_or(CronRefused::NeverRuns)?;
        let mut s = held(&self.state);
        let pace = Pace::Cron { cron, recurring };
        let task = (s.add(now, prompt, pace, Some(next), 0))
            .map_err(|TooMany| CronRefused::TooMany)?
            .clone();
        self.kept(&task, true);
        Ok(task)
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
            None => s.add(now, prompt.unwrap_or_default(), Pace::SelfPaced, None, 1)?,
        };
        let new_prompt = started || prompt.is_some_and(|p| p != task.prompt);
        if let Some(prompt) = prompt {
            task.prompt = prompt.to_string();
        }
        task.next = Some(now.saturating_add(delay_ms));
        task.reminded = false;
        // Scheduled by the model: it runs, after a `-p` resume too.
        task.dormant = false;
        let task = task.clone();
        self.kept(&task, new_prompt);
        Ok((task, started))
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
        let task = take_self_paced(&mut held(&self.state).tasks)?;
        self.ended(&task);
        Some(task)
    }

    /// End the loop `id`.
    pub(crate) fn stop(&self, id: &str) -> Option<LoopTask> {
        let tasks = &mut held(&self.state).tasks;
        let at = tasks.iter().position(|t| t.id == id)?;
        let task = tasks.remove(at);
        self.ended(&task);
        Some(task)
    }

    /// End every loop: how many there were.
    pub(crate) fn stop_all(&self) -> usize {
        let tasks = std::mem::take(&mut held(&self.state).tasks);
        for task in &tasks {
            self.ended(task);
        }
        tasks.len()
    }

    /// Every loop, oldest first.
    pub(crate) fn list(&self) -> Vec<LoopTask> {
        held(&self.state).tasks.clone()
    }

    /// Whether a loop will run again by itself: a fixed or cron one, or a
    /// self-paced one whose next run is scheduled. The conversation can
    /// then still be woken, so a text reply is no real end (no quiet
    /// nudge), and a host that settles when idle (`-p`) waits. A dormant
    /// loop never runs by itself.
    pub(crate) fn armed(&self) -> bool {
        held(&self.state).tasks.iter().any(LoopTask::scheduled)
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
        let Some(at) = (s.tasks.iter())
            .position(|t| t.pace == Pace::SelfPaced && t.next.is_none() && !t.dormant)
        else {
            return TurnEnd::Pass;
        };
        let task = &mut s.tasks[at];
        if task.reminded {
            let task = s.tasks.remove(at);
            self.ended(&task);
            return TurnEnd::Ended(task);
        }
        task.reminded = true;
        TurnEnd::Remind(text::reminder(task))
    }

    /// The loops a resumed session kept (its `records`, D107), back in this
    /// hub as they stood when last recorded, their ids going on from the
    /// highest one used.
    ///
    /// [`Resumed::Running`]: a run due while nothing ran is due now, so the
    /// first idle tick makes it: ONE run for a fixed or cron loop, however
    /// many slots it missed, the self-paced loop's scheduled run, a loop's
    /// last run when its life ended meanwhile. A one-shot cron loop whose
    /// run came meanwhile is not run: it ends (recorded, so it is not
    /// handed again), and the model is handed it to ask the human whether
    /// to run it now (Claude Code's rule for its missed one-shot tasks).
    ///
    /// [`Resumed::Dormant`] (`-p`): every loop comes back as it stood and
    /// none runs or keeps the host waiting; nothing is recorded, so a later
    /// resume without `-p` finds them as they were.
    pub(crate) fn restore(&self, records: &[ToolRecord], resumed: Resumed) -> Restored {
        let now = self.now();
        let kept = record::read(records);
        let mut restored = Restored {
            unreadable: kept.unreadable,
            ..Restored::default()
        };
        let mut s = held(&self.state);
        s.last_id = s.last_id.max(kept.last_id);
        for mut task in kept.tasks {
            let missed = task.pace.once() && task.next.is_some_and(|n| n <= now);
            if missed && resumed == Resumed::Running {
                self.ended(&task);
                restored.missed.push(task);
            } else if s.tasks.len() < MAX_LOOPS {
                task.dormant = resumed == Resumed::Dormant;
                restored.going_on.push(task.clone());
                s.tasks.push(task);
            } else {
                restored.over_cap += 1;
            }
        }
        drop(s);
        if !restored.missed.is_empty() {
            self.inbox.submit(text::missed(&restored.missed));
        }
        restored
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
            .filter(|t| t.scheduled())
            .filter_map(|t| t.next)
            .min()?;
        Some(next.saturating_sub(self.now()))
    }

    /// Every run that is due goes into the inbox, between turns. A fixed
    /// or cron loop's next run is its first time slot after now (a slot
    /// missed while a turn ran is not made up), and a slot that comes while
    /// its last run is unread is skipped; a self-paced one waits for the
    /// model again; a one-shot one ends. A loop past its life runs this
    /// once more, and ends.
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
            let Some(next) = t.next.filter(|n| *n <= now && !t.dormant) else {
                return true;
            };
            let mut last = now >= t.expires || t.pace.once();
            let slotted = match &t.pace {
                Pace::Every(every) => {
                    let every = (*every).max(MIN_EVERY_MS);
                    let behind = now.saturating_sub(next) / every + 1;
                    t.next = Some(next.saturating_add(behind.saturating_mul(every)));
                    true
                }
                Pace::Cron {
                    cron,
                    recurring: true,
                } => {
                    t.next = self.zone.next(cron, now);
                    // No match ahead: this run is its last.
                    last |= t.next.is_none();
                    true
                }
                Pace::Cron { .. } | Pace::SelfPaced => {
                    t.next = None;
                    false
                }
            };
            // Skipped: nothing to record, the slot a resume would find
            // past makes the same one run.
            if slotted && t.unread && !last {
                return true;
            }
            t.runs = t.runs.saturating_add(1);
            t.unread = true;
            runs.push(text::run(t, now, last));
            if last {
                self.ended(t);
            } else {
                self.kept(t, false);
            }
            !last
        });
        runs
    }
}

/// A resumed session's loops back in `loops` (its `records`, D107), the
/// human told of each: which go on and when they run next, which one-shot
/// loops were missed; dormant, run by nothing, in a host that settles when
/// idle (`resumed`). With loops off now, none goes on, and the human is
/// told how many the session kept.
#[cfg(feature = "durable")]
pub(crate) fn restore(
    hooks: &crate::RuntimeHooks,
    loops: Option<&LoopHub>,
    records: &[ToolRecord],
    resumed: Resumed,
) {
    let Some(loops) = loops else {
        let kept = record::read(records).tasks.len();
        if kept > 0 {
            hooks.warn(&format!(
                "This session kept {kept} loop(s), and loops are off now (the `loops` setting): none goes on."
            ));
        }
        return;
    };
    let restored = loops.restore(records, resumed);
    if resumed == Resumed::Dormant && !restored.going_on.is_empty() {
        hooks.info(&format!(
            "This session kept {} loop(s): none runs in this print-mode run, and a resume without -p runs them.",
            restored.going_on.len()
        ));
    }
    let now = loops.now();
    for t in restored
        .going_on
        .iter()
        .filter(|_| resumed == Resumed::Running)
    {
        let when = match t.next {
            Some(n) if n <= now => {
                "its run due while haest was not running is made next, between turns".to_string()
            }
            Some(n) => format!("next run in {}", text::span(n - now)),
            None => "it runs again only when the model schedules it (ScheduleWakeup)".to_string(),
        };
        hooks.info(&format!(
            "Loop {} ({}) goes on: {when}.",
            t.id,
            text::pace(t)
        ));
    }
    for t in &restored.missed {
        hooks.info(&format!(
            "One-shot loop {} ({}) came due while haest was not running: it ended unrun, and the model asks you whether to run it now.",
            t.id,
            text::pace(t)
        ));
    }
    if restored.unreadable > 0 {
        hooks.warn(&format!(
            "{} loop(s) of this session do not read as a loop (a newer haest's, or an edited file): skipped.",
            restored.unreadable
        ));
    }
    if restored.over_cap > 0 {
        hooks.warn(&format!(
            "{} loop(s) of this session are past the cap of {MAX_LOOPS}: skipped.",
            restored.over_cap
        ));
    }
}

/// Take the self-paced loop out of `tasks`.
fn take_self_paced(tasks: &mut Vec<LoopTask>) -> Option<LoopTask> {
    let at = tasks.iter().position(|t| t.pace == Pace::SelfPaced)?;
    Some(tasks.remove(at))
}

#[cfg(test)]
mod tests;
