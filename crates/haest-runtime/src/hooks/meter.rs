//! The meter (the `meter` setting, after Freehand's): what main's model
//! calls used so far ([`Meter`]), the line the model reads after a step
//! that ran tools ([`MeterReading`]), in the step note
//! [`RuntimeHooks::step_note`] adds, and what main's system prompt says of
//! it ([`PROMPT_NOTE`]).

use std::{fmt, sync::Mutex, time::Duration};

use haest_core::{
    Agent, Message, Usage,
    session::{ReplayedSession, SessionRecord},
};

use super::{RuntimeHooks, held};

/// What main's system prompt says of the meter.
pub(super) const PROMPT_NOTE: &str = "After each step that ran tools, a line follows with the step number, the context size, the tokens and cost so far, and the time elapsed.";

/// What the meter counts of the conversation: main's answers, kept as they
/// land ([`RuntimeHooks::on_message`](haest_core::AgentHooks::on_message)),
/// so an edit of the history never takes back what was spent, and when it
/// began. A resume starts from the session file's ([`RuntimeHooks::resumed`]),
/// so the counts and the time are the conversation's, as the ledger's cost is.
pub(super) struct Meter {
    /// When the conversation began, in ms since the epoch, and main's model
    /// calls since, and the tokens they used.
    counts: Mutex<Counts>,
}

#[derive(Clone)]
struct Counts {
    started_ms: u64,
    answers: u64,
    usage: Usage,
}

impl Meter {
    /// A meter that counts from `started_ms`, with nothing spent.
    pub(super) fn new(started_ms: u64) -> Self {
        Self {
            counts: Mutex::new(Counts {
                started_ms,
                answers: 0,
                usage: Usage::default(),
            }),
        }
    }

    /// `answers` more of main's answers, which used `usage`.
    fn add(&self, answers: u64, usage: &Usage) {
        let mut counts = held(&self.counts);
        counts.answers = counts.answers.saturating_add(answers);
        counts.usage += usage;
    }

    /// The meter for `agent` at `now_ms`: its context and window, the
    /// conversation's spend, and the counts.
    fn reading(&self, agent: &Agent, now_ms: u64) -> MeterReading {
        let counts = held(&self.counts).clone();
        let ledger = agent.deps().shared().ledger();
        MeterReading {
            step: counts.answers,
            context: agent.context_tokens(),
            window: agent.context_window(),
            usage: counts.usage,
            usd: ledger.map(|l| l.snapshot().usd).filter(|usd| *usd > 0.0),
            elapsed: Duration::from_millis(now_ms.saturating_sub(counts.started_ms)),
        }
    }
}

/// One meter line's values; its `Display` is the line:
/// `[haest] step 3 | context 1200 / 200000 tokens | total in 1050 (cached 900) out 40 | $0.0084 | 1.5 min elapsed`.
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
    /// Since the conversation began.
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
            write!(f, " | {}", dollars(usd))?;
        }
        let minutes = self.elapsed.as_secs_f64() / 60.0;
        write!(f, " | {minutes:.1} min elapsed")
    }
}

/// `usd` in dollars: to the hundredth from $1 on, to the ten-thousandth
/// below, where a cheap model's steps would all read $0.00.
fn dollars(usd: f64) -> String {
    if usd < 1.0 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

impl RuntimeHooks {
    /// One more of main's answers, which used `usage`, on the meter.
    pub(super) fn count_answer(&self, usage: &Usage) {
        if let Some(meter) = &self.0.meter {
            meter.add(1, usage);
        }
    }

    /// A resumed conversation on the meter before this run: its answers,
    /// the tokens they used, and when it began (when `saved` knows).
    pub(crate) fn resumed(&self, saved: &ReplayedSession) {
        if let Some(meter) = &self.0.meter {
            meter.add(saved.answer_count, &saved.answer_usage);
            if let Some(started_ms) = saved.started_ms {
                held(&meter.counts).started_ms = started_ms;
            }
        }
    }

    /// The step note: one user message for main's model, at `now_ms`, with
    /// what haest says of an edit of the history file whenever it has
    /// something to say, and after a step that ran tools (the last message
    /// is a tool result) the meter line, with `meter` on. Neither: nothing.
    /// The session file records it as it records main's own messages, so a
    /// resume has it.
    pub(super) fn step_note(&self, agent: &mut Agent, now_ms: u64) {
        let mut lines = self.take_history_lines();
        let stepped = matches!(agent.history().last(), Some(Message::Tool(_)));
        if let Some(meter) = self.0.meter.as_ref().filter(|_| stepped) {
            lines.push(meter.reading(agent, now_ms).to_string());
        }
        if lines.is_empty() {
            return;
        }
        let message = Message::user(lines.join("\n"));
        agent.push_message(message.clone());
        self.append(&SessionRecord::Message {
            t: now_ms,
            n: None,
            message,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(window: Option<u64>, usd: Option<f64>) -> MeterReading {
        let usage = Usage::default()
            .with_input(100)
            .with_cache_read(900)
            .with_cache_write(50)
            .with_output(40);
        MeterReading {
            step: 3,
            context: 1200,
            window,
            usage,
            usd,
            elapsed: Duration::from_secs(90),
        }
    }

    /// The numbers in `line`, in order.
    fn numbers(line: &str) -> Vec<f64> {
        (line.split(|c: char| !c.is_ascii_digit() && c != '.'))
            .filter_map(|w| w.trim_matches('.').parse().ok())
            .collect()
    }

    #[test]
    fn the_line_names_the_window_and_the_cost_only_when_they_are_known() {
        // The step, the context, the window, the input (uncached, cached
        // and written to the cache), the cached, the output, the cost, the
        // minutes.
        let known = reading(Some(200_000), Some(0.84)).to_string();
        let all = [3.0, 1200.0, 200_000.0, 1050.0, 900.0, 40.0, 0.84, 1.5];
        assert_eq!(numbers(&known), all, "{known}");
        let unknown = reading(None, None).to_string();
        let some = [3.0, 1200.0, 1050.0, 900.0, 40.0, 1.5];
        assert_eq!(numbers(&unknown), some, "{unknown}");
        assert!(!unknown.contains('$'), "{unknown}");
    }

    /// Regression: Haiku's $0.0022 read as $0.00.
    #[test]
    fn a_cost_under_a_dollar_keeps_four_decimals() {
        assert_eq!(dollars(0.0022), "$0.0022");
        assert_eq!(dollars(0.84), "$0.8400");
        assert_eq!(dollars(1.5), "$1.50");
        assert_eq!(dollars(12.345), "$12.35");
        let line = reading(None, Some(0.0022)).to_string();
        assert!(line.contains(&dollars(0.0022)), "{line}");
    }

    #[test]
    fn each_answer_counts_a_step_and_adds_its_tokens() {
        let meter = Meter::new(0);
        meter.add(1, &Usage::default().with_input(10).with_output(5));
        meter.add(1, &Usage::default().with_cache_read(7).with_output(1));
        let Counts { answers, usage, .. } = held(&meter.counts).clone();
        assert_eq!(answers, 2);
        assert_eq!((usage.input, usage.cache_read, usage.output), (10, 7, 6));
    }
}
