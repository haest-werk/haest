//! The guard as the [`TurnSite`]: what a turn's meters read, its thresholds
//! checked at the step boundary and before every model call, and the live
//! wind-down watch its tools ask.

use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use super::{Stop, TurnGuard};
use crate::{
    caps::TurnCaps,
    deps::Clock,
    ledger::Ledger,
    messages::{Usage, add_cost},
    remedy::Limit,
    threshold::{Action, Crossing, Meter, Parts, Reading, Scope, Thresholds, TurnSite, Watch},
    tool::ToolOutput,
    tool_exec::tool_spend,
    wind_down::{WindDownWatch, WindingDown},
};

/// An agent's thresholds and which have fired, across its turns: shared by
/// the agent and its running turn's guard.
#[derive(Clone, Default)]
pub(crate) struct SharedWatch(Arc<Mutex<Watch<TurnSite>>>);

impl SharedWatch {
    /// Shares `watch`.
    pub(crate) fn new(watch: Watch<TurnSite>) -> Self {
        Self(Arc::new(Mutex::new(watch)))
    }

    /// A copy of the watch, to read with no lock held.
    pub(crate) fn get(&self) -> Watch<TurnSite> {
        self.lock().clone()
    }

    /// A copy of what it watches.
    fn thresholds(&self) -> Thresholds<TurnSite> {
        self.lock().thresholds().clone()
    }

    /// Change the watch.
    pub(crate) fn update<R>(&self, f: impl FnOnce(&mut Watch<TurnSite>) -> R) -> R {
        f(&mut self.lock())
    }

    /// Held while haest reads or changes the watch. The only host code that
    /// runs under it is the drop of a threshold the watch lets go of, which
    /// must not panic ([`Threshold`](crate::threshold::Threshold)).
    fn lock(&self) -> MutexGuard<'_, Watch<TurnSite>> {
        self.0
            .lock()
            .expect("the agent's thresholds' lock poisoned")
    }
}

/// One turn's side of its thresholds.
#[derive(Default)]
pub(super) struct TurnThresholds {
    /// The agent's watch, across turns; a guard of its own unless the agent
    /// hands it one.
    watch: SharedWatch,
    /// What the last model call sent: the context's size.
    pub(super) context: u64,
    /// The turn has said it is winding down (once a turn), on this meter.
    winding: Option<Meter>,
    /// The turn's spend as its tools see it: the loop's when the tools of the
    /// last answer started, plus what each of them spent since.
    spent: Arc<Mutex<Usage>>,
}

/// A fired threshold as a durable run's record names it: its place in the
/// list, what it does and what it reads ("threshold 0: remind on steps").
fn record_key(index: usize, t: &Parts) -> String {
    format!("threshold {index}: {} on {}", t.action, t.meter)
}

impl TurnThresholds {
    /// The thresholds that have fired, as a durable run records them.
    pub(super) fn fired_keys(&self) -> Vec<String> {
        let watch = self.watch.get();
        let fired = watch.fired().enumerate().filter(|(_, (_, fired))| *fired);
        fired.map(|(i, (t, _))| record_key(i, t)).collect()
    }

    /// Takes the thresholds `keys` name as fired, a resumed turn's: none
    /// fires again before it would have, and a turn that said it is winding
    /// down does not say it twice. A key naming no threshold in this list
    /// (the host changed it) is skipped.
    pub(super) fn restore_fired(&mut self, keys: &[String]) {
        let winding = self.watch.update(|watch| {
            let named: Vec<(usize, Parts)> = watch
                .fired()
                .enumerate()
                .filter(|(i, (t, _))| keys.contains(&record_key(*i, t)))
                .map(|(i, (t, _))| (i, *t))
                .collect();
            let mut winding = None;
            for (i, t) in named {
                watch.set_fired(i);
                winding = winding.or((t.action == Action::WindDown).then_some(t.meter));
            }
            winding
        });
        self.winding = self.winding.or(winding);
    }

    /// A tool answered: its own spend, and a subagent's, count from now on.
    pub(super) fn answered(&self, out: &ToolOutput) {
        let paid = tool_spend(out);
        if paid != 0.0 {
            let mut spent = spend(&self.spent);
            spent.cost_usd = Some(add_cost(spent.cost_usd.unwrap_or(0.0), Some(paid)));
        }
    }
}

/// The turn's spend as its tools see it. The lock is held only to copy it in
/// or out or add a cost, never while host code runs, so a poisoned one is a
/// bug here.
fn spend(spent: &Mutex<Usage>) -> MutexGuard<'_, Usage> {
    spent.lock().expect("the turn's spend lock poisoned")
}

/// A turn's meters at one moment.
struct TurnReadings {
    caps: Option<TurnCaps>,
    steps: u64,
    elapsed: Duration,
    usage: Usage,
    context: u64,
    /// The conversation's USD and unpriced tokens; None without a ledger.
    conversation: Option<[Reading; 2]>,
}

impl TurnReadings {
    fn read(&self, meter: Meter) -> Option<Reading> {
        let caps = self.caps.as_ref();
        let capped = |cap: f64| (cap > 0.0).then_some(cap);
        let turn = |value: f64, cap: Option<f64>, limit: Option<Limit>| Reading {
            cap,
            limit,
            ..Reading::new(meter, value)
        };
        Some(match meter {
            Meter::Steps => turn(
                self.steps as f64,
                caps.and_then(|c| capped(f64::from(c.max_turn_steps))),
                caps.map(TurnCaps::steps_limit),
            ),
            Meter::WallTime => turn(
                self.elapsed.as_secs_f64(),
                caps.and_then(|c| capped(c.max_turn_time.as_secs_f64())),
                caps.map(TurnCaps::time_limit),
            ),
            Meter::Usd(Scope::Turn) => turn(
                self.usage.cost_usd.unwrap_or(0.0),
                caps.and_then(|c| capped(c.max_turn_usd)),
                caps.map(TurnCaps::usd_limit),
            )
            .with_estimated(self.usage.estimated),
            Meter::Tokens(Scope::Turn) => turn(
                self.usage.context_tokens() as f64,
                caps.and_then(|c| capped(c.max_turn_tokens as f64)),
                caps.map(|c| Limit::TurnTokens(c.max_turn_tokens)),
            ),
            Meter::ContextTokens => turn(
                self.context as f64,
                caps.and_then(|c| capped(c.context_window as f64)),
                None,
            ),
            Meter::Usd(Scope::Conversation) | Meter::Tokens(Scope::Conversation) => {
                return self.conversation?.into_iter().find(|r| r.meter == meter);
            }
            Meter::Turns => return None,
        })
    }
}

/// How long since `started` on `clock`.
fn since(clock: &dyn Clock, started: u64) -> Duration {
    Duration::from_millis(clock.now_ms().saturating_sub(started))
}

fn conversation(ledger: Option<&Ledger>) -> Option<[Reading; 2]> {
    ledger.map(Ledger::readings)
}

impl TurnGuard {
    /// This turn checks the agent's thresholds (`watch`); the context held
    /// `context` tokens when it started.
    pub(crate) fn with_thresholds(mut self, watch: SharedWatch, context: u64) -> Self {
        self.turn.watch = watch;
        self.turn.context = context;
        self
    }

    fn readings(&self, usage: &Usage, caps: Option<&TurnCaps>) -> TurnReadings {
        TurnReadings {
            caps: caps.cloned(),
            steps: self.steps,
            elapsed: since(self.clock.as_ref(), self.started),
            usage: usage.clone(),
            context: self.turn.context,
            conversation: conversation(self.ledger.as_ref()),
        }
    }

    /// The thresholds that take `action` and fire now.
    fn crossed(&self, usage: &Usage, caps: Option<&TurnCaps>, action: Action) -> Vec<Crossing> {
        let readings = self.readings(usage, caps);
        self.turn
            .watch
            .update(|watch| watch.check(|m| readings.read(m), action))
    }

    /// The reminders due now: the texts, then each closing once.
    pub(super) fn reminders(
        &self,
        usage: &Usage,
        caps: Option<&TurnCaps>,
    ) -> (Vec<String>, Vec<String>) {
        let due = self.crossed(usage, caps, Action::Remind);
        let texts = due.iter().map(Crossing::text).collect();
        let mut closings: Vec<String> = Vec::new();
        for closing in due.iter().filter_map(|c| c.threshold().closing()) {
            if !closings.iter().any(|seen| seen == closing) {
                closings.push(closing.to_string());
            }
        }
        (texts, closings)
    }

    /// What the human must hear now, each with the host's remedy.
    pub(crate) fn warnings(&self, usage: &Usage, caps: Option<&TurnCaps>) -> Vec<String> {
        let due = self.crossed(usage, caps, Action::Warn);
        due.iter()
            .map(|c| c.remedied_text(&self.remedies))
            .collect()
    }

    /// Why a threshold stops the turn now, with the host's remedy; None to go on.
    pub(super) fn threshold_stop(&self, usage: &Usage, caps: Option<&TurnCaps>) -> Option<Stop> {
        let due = self.crossed(usage, caps, Action::Stop);
        let first = due.first()?;
        let text = format!("Turn stopped: {}", first.text());
        Some(Stop {
            text: first.reading().remedied(text, &self.remedies),
            limit: first.reading().limit,
        })
    }

    /// The wind-down notice due now: the first time this turn a wind-down
    /// threshold fires, then never again this turn.
    pub(crate) fn wind_down_notice(
        &mut self,
        usage: &Usage,
        caps: Option<&TurnCaps>,
    ) -> Option<String> {
        let due = self.crossed(usage, caps, Action::WindDown);
        let first = due.first()?;
        if self.turn.winding.is_some() {
            return None;
        }
        self.turn.winding = Some(first.reading().meter);
        Some(WindingDown::of(first, &self.remedies).notice())
    }

    /// The cap this turn wound down on, once it said so; None before, and
    /// for a wind-down on a meter with no cap.
    pub(crate) fn wound_down(&self, usage: &Usage, caps: Option<&TurnCaps>) -> Option<Limit> {
        let meter = self.turn.winding?;
        self.readings(usage, caps).read(meter)?.limit
    }

    /// What the tools of one model answer ask: `usage` is the turn's spend as
    /// they start, `caps` the turn's caps for them. Live: a wind-down
    /// threshold past its mark now, whether or not it fired.
    pub(crate) fn wind_down_watch(&self, usage: &Usage, caps: Option<TurnCaps>) -> WindDownWatch {
        let thresholds = self.turn.watch.thresholds();
        if !thresholds
            .entries()
            .any(|(_, p)| p.action == Action::WindDown)
        {
            return WindDownWatch::default();
        }
        *spend(&self.turn.spent) = usage.clone();
        let spent = self.turn.spent.clone();
        let (clock, started, steps) = (self.clock.clone(), self.started, self.steps);
        let (ledger, remedies) = (self.ledger.clone(), self.remedies.clone());
        let context = self.turn.context;
        WindDownWatch::new(move || {
            let readings = TurnReadings {
                caps: caps.clone(),
                steps,
                elapsed: since(clock.as_ref(), started),
                usage: spend(&spent).clone(),
                context,
                conversation: conversation(ledger.as_ref()),
            };
            let past = thresholds.past(|m| readings.read(m), Action::WindDown)?;
            Some(WindingDown::of(&past, &remedies))
        })
    }
}
