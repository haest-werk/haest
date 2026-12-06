//! The meter (the `meter` setting, after Freehand's): what main's model
//! calls used so far ([`Meter`]), and the line the model reads after a step
//! that ran tools ([`MeterReading`]), in the message
//! [`RuntimeHooks::step_note`] adds.

use std::{
    fmt,
    sync::Mutex,
    time::{Duration, Instant},
};

use haest_core::{Agent, Message, Usage, now_ms, session::SessionRecord};

use super::{RuntimeHooks, held};

/// What the meter counts of main's answers since the runtime started: kept
/// as they land ([`RuntimeHooks::on_message`](haest_core::AgentHooks::on_message)),
/// so an edit of the history never takes back what was spent.
pub(super) struct Meter {
    /// When the runtime started: the time elapsed counts from here.
    started: Instant,
    /// Main's model calls so far, and the tokens they used.
    counts: Mutex<(u64, Usage)>,
}

impl Meter {
    /// A meter that counts from `started`, with nothing spent.
    pub(super) fn new(started: Instant) -> Self {
        Self {
            started,
            counts: Mutex::default(),
        }
    }

    /// One more of main's answers, which used `usage`.
    pub(super) fn answered(&self, usage: &Usage) {
        let mut counts = held(&self.counts);
        counts.0 = counts.0.saturating_add(1);
        counts.1 += usage;
    }

    /// The meter for `agent` at `now`: its context and window, the
    /// conversation's spend, and the counts.
    fn reading(&self, agent: &Agent, now: Instant) -> MeterReading {
        let (step, usage) = held(&self.counts).clone();
        let ledger = agent.deps().shared().ledger();
        MeterReading {
            step,
            context: agent.context_tokens(),
            window: agent.context_window(),
            usage,
            usd: ledger.map(|l| l.snapshot().usd).filter(|usd| *usd > 0.0),
            elapsed: now.saturating_duration_since(self.started),
        }
    }
}

/// One meter line's values; its `Display` is the line:
/// `[haest] step 3 | context 1200 / 200000 tokens | total in 1050 (cached 900) out 40 | $0.84 | 1.5 min elapsed`.
#[derive(Debug, Clone, PartialEq)]
struct MeterReading {
    /// Main's model calls so far.
    step: u64,
    /// What the last call filled of the context window, in tokens.
    context: u64,
    /// The window, in tokens; None (left out of the line) when unknown.
    window: Option<u64>,
    /// The tokens main's calls used so far.
    usage: Usage,
    /// The conversation's spend in USD; None (left out) when nothing was priced.
    usd: Option<f64>,
    /// Since the runtime started.
    elapsed: Duration,
}

/// The input counts every token read: uncached, from the cache and written to it.
impl fmt::Display for MeterReading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[haest] step {} | context {}", self.step, self.context)?;
        if let Some(window) = self.window {
            write!(f, " / {window}")?;
        }
        let u = &self.usage;
        let input = (u.input)
            .saturating_add(u.cache_read)
            .saturating_add(u.cache_write);
        let (cached, out) = (u.cache_read, u.output);
        write!(f, " tokens | total in {input} (cached {cached}) out {out}")?;
        if let Some(usd) = self.usd {
            write!(f, " | ${usd:.2}")?;
        }
        let minutes = self.elapsed.as_secs_f64() / 60.0;
        write!(f, " | {minutes:.1} min elapsed")
    }
}

impl RuntimeHooks {
    /// After a step that ran tools (the last message is a tool result), one
    /// user message for main's model: what haest says of an edit of the
    /// history file, then the meter line with `meter` on, `now` its time.
    /// Neither: nothing. The session file records it as it records main's
    /// own messages, so a resume has it.
    pub(super) fn step_note(&self, agent: &mut Agent, now: Instant) {
        if !matches!(agent.history().last(), Some(Message::Tool(_))) {
            return;
        }
        let mut lines = self.take_history_notes();
        if let Some(meter) = &self.0.meter {
            lines.push(meter.reading(agent, now).to_string());
        }
        if lines.is_empty() {
            return;
        }
        let message = Message::user(lines.join("\n"));
        let mut history = agent.history().to_vec();
        history.push(message.clone());
        agent.replace_history(history);
        self.append(&SessionRecord::Message {
            t: now_ms(),
            n: None,
            message,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_the_window_and_the_cost_only_when_they_are_known() {
        let usage = Usage::default()
            .with_input(100)
            .with_cache_read(900)
            .with_cache_write(50)
            .with_output(40);
        let known = MeterReading {
            step: 3,
            context: 1200,
            window: Some(200_000),
            usage,
            usd: Some(0.84),
            elapsed: Duration::from_secs(90),
        };
        assert_eq!(
            known.to_string(),
            "[haest] step 3 | context 1200 / 200000 tokens | total in 1050 (cached 900) out 40 | $0.84 | 1.5 min elapsed"
        );
        let unknown = MeterReading {
            window: None,
            usd: None,
            ..known
        };
        assert_eq!(
            unknown.to_string(),
            "[haest] step 3 | context 1200 tokens | total in 1050 (cached 900) out 40 | 1.5 min elapsed"
        );
    }

    #[test]
    fn each_answer_counts_a_step_and_adds_its_tokens() {
        let started = Instant::now();
        let meter = Meter::new(started);
        meter.answered(&Usage::default().with_input(10).with_output(5));
        meter.answered(&Usage::default().with_cache_read(7).with_output(1));
        let (step, usage) = held(&meter.counts).clone();
        assert_eq!(step, 2);
        assert_eq!((usage.input, usage.cache_read, usage.output), (10, 7, 6));
    }
}
