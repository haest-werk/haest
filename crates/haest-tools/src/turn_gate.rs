//! THE PING-PONG GUARD. A turn another conversation or agent started -- or a
//! background job finishing -- is not a human deciding to spend. Two agents
//! that answer each other start turns forever, each one under the turn caps,
//! and so does a model that keeps starting jobs whose exit wakes it again -- so
//! the host counts the turns in a row with no human message between them. From
//! half the cap each turn's input opens with haest's note of the count; at the
//! cap further messages are HELD -- kept, never dropped -- and ride in ahead of
//! the human's next message, each its own message, never inside theirs.
//!
//! The host runs what reaches its [`crate::Inbox`] through [`AgentTurnGate::agent_turn`],
//! and the human's own messages through [`AgentTurnGate::human`].
//!
//! The gate is a threshold site ([`AgentTurnSite`]): the nudge is its default
//! threshold, and [`AgentTurnGate::with_thresholds`] changes it.

use std::fmt;

use haest_core::{
    __private::counted,
    InputPart, TurnInput,
    remedy::{Limit, Remedies},
    threshold::{
        Action, Crossing, Mark, Meter, NUDGE_SHARE, Reading, Rearm, Site, Threshold, ThresholdRef,
        Thresholds, Watch,
    },
};

/// Checked by an [`AgentTurnGate`] at every turn no human started: reads
/// [`Meter::Turns`] (the turns in a row so far, this one included, against
/// the gate's cap), and reminds the model (haest's note ahead of the turn's
/// input) or warns the human (the gate's notice).
///
/// Its default is the gate's nudge: from half the cap ([`NUDGE_SHARE`]) every
/// such turn carries the count.
#[derive(Debug, Clone, Copy)]
pub struct AgentTurnSite;

impl Site for AgentTurnSite {
    const NAME: &'static str = "on a turn no human started";

    fn serves(meter: Meter, action: Action) -> bool {
        meter == Meter::Turns && matches!(action, Action::Remind | Action::Warn)
    }

    fn defaults() -> Vec<ThresholdRef> {
        vec![StreakNudge.into()]
    }
}

/// The gate's nudge: the streak, and where it holds.
struct StreakNudge;

impl Threshold for StreakNudge {
    fn meter(&self) -> Meter {
        Meter::Turns
    }
    fn mark(&self) -> Mark {
        Mark::share(NUDGE_SHARE)
    }
    fn action(&self) -> Action {
        Action::Remind
    }
    fn rearm(&self) -> Rearm {
        Rearm::NextTurn
    }
    fn text(&self, r: &Reading) -> String {
        format!(
            "This is turn {:.0} in a row started by another conversation or a background job, with no message from the human since. If you are trading messages with another agent or restarting jobs, make sure it is still going somewhere; if it is not, stop. At {:.0} haest holds further messages until the human posts.",
            r.value,
            r.cap.unwrap_or_default()
        )
    }
}

/// The counter between the inbox and the agent: how many turns in a row ran
/// with no human message, and what is held once that reaches the cap.
///
/// Not thread-safe on its own (`&mut self`): a host keeps it beside its inbox
/// queue, behind the same lock.
///
/// # Examples
///
/// ```
/// use haest_core::{InputPart, TurnInput};
/// use haest_tools::AgentTurnGate;
///
/// let mut gate = AgentTurnGate::new(4, |notice| eprintln!("{notice}"));
/// assert_eq!(gate.agent_turn("m1"), Some(TurnInput::from("m1")));
/// // From half the cap a turn runs with haest's note ahead of its message.
/// for m in ["m2", "m3", "m4"] {
///     let input = gate.agent_turn(m).ok_or("held too soon")?;
///     assert!(matches!(input.parts(), [InputPart::Note(_), InputPart::Message(t)] if t == m));
/// }
/// // At the cap it is held (and the human hears why, once).
/// assert_eq!(gate.agent_turn("m5"), None);
/// assert_eq!(gate.held(), 1);
/// // The human's next turn carries what was held ahead of their message,
/// // each its own message, and the count starts over.
/// let input = gate.human("what happened?");
/// let [InputPart::Note(_), InputPart::Message(held), InputPart::Message(typed)] = input.parts()
/// else {
///     return Err("not the held note, the held message, the human's");
/// };
/// assert_eq!((held.as_str(), typed.as_str()), ("m5", "what happened?"));
/// assert_eq!(gate.held(), 0);
/// assert_eq!(gate.agent_turn("m6"), Some(TurnInput::from("m6")));
/// # Ok::<(), &str>(())
/// ```
pub struct AgentTurnGate {
    /// Turns in a row with no human message; 0 = no cap.
    cap: u32,
    /// The human must hear this (once per hold).
    notice: Box<dyn Fn(&str) + Send + Sync>,
    remedies: Remedies,
    streak: u32,
    held: Vec<TurnInput>,
    thresholds: Watch<AgentTurnSite>,
}

impl fmt::Debug for AgentTurnGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentTurnGate")
            .field("cap", &self.cap)
            .field("streak", &self.streak)
            .field("held", &self.held.len())
            .finish_non_exhaustive()
    }
}

impl AgentTurnGate {
    /// A gate that holds at `cap` turns in a row with no human message (0 =
    /// never). `notice` tells the human, once per hold, that messages are
    /// being held and why.
    pub fn new(cap: u32, notice: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            cap,
            notice: Box::new(notice),
            remedies: Remedies::default(),
            streak: 0,
            held: Vec::new(),
            thresholds: Watch::default(),
        }
    }

    /// The host's way past the cap ([`Limit::AgentTurns`]), added to the
    /// notice that messages are being held: [`Remedies`], or the closure
    /// that writes them.
    #[must_use]
    pub fn with_remedies(mut self, remedies: impl Into<Remedies>) -> Self {
        self.remedies = remedies.into();
        self
    }

    /// What every turn no human started checks, in place of the nudge
    /// ([`AgentTurnSite`]).
    #[must_use]
    pub fn with_thresholds(mut self, thresholds: Thresholds<AgentTurnSite>) -> Self {
        self.thresholds = Watch::new(thresholds);
        self
    }

    /// The cap from the next turn on (0 = never holds), the streak as it is.
    /// What is held once the streak is under it runs with the next turn no
    /// human started ([`agent_turn`](Self::agent_turn)), or with the human's
    /// message, whichever is first.
    pub fn set_cap(&mut self, cap: u32) {
        self.cap = cap;
    }

    /// The human posted `text`: the streak ends, and anything held rides in
    /// ahead of their message ([`Held::to_input`]). Returns the input to
    /// run: the human's message last, holding `text` alone.
    pub fn human(&mut self, text: &str) -> TurnInput {
        self.take_for_human().to_input().with_message(text)
    }

    /// The human posted, for a host that may not get their message to the
    /// model (a stop first): the streak ends and what was held is taken, as
    /// with [`human`](Self::human), and both come back as they were taken.
    /// A turn that never read the message hands them back
    /// ([`give_back`](Self::give_back)); one that read it is done with them.
    pub fn take_for_human(&mut self) -> Held {
        Held {
            turns: std::mem::take(&mut self.held),
            streak: std::mem::take(&mut self.streak),
        }
    }

    /// `held` again, taken for a human's message no turn read: its turns
    /// held again, ahead of what was held since, and its streak back, with
    /// the turns counted since added: no human message came between them.
    pub fn give_back(&mut self, held: Held) {
        let Held { mut turns, streak } = held;
        turns.append(&mut self.held);
        self.held = turns;
        self.streak = self.streak.saturating_add(streak);
    }

    /// Let go of every held part `keep` is false for, such as one whose
    /// sender took it back; a turn with none left is not held any more.
    pub fn retain(&mut self, mut keep: impl FnMut(&InputPart) -> bool) {
        for turn in &mut self.held {
            *turn = std::mem::take(turn).into_iter().filter(&mut keep).collect();
        }
        self.held.retain(|turn| !turn.is_empty());
    }

    /// How many turns' inputs it holds until the human posts: what closing
    /// the conversation now would drop. One turn's input may carry several
    /// arrivals, as the host took them for one turn.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// A turn the human did not start, on `input`. The input to run it with
    /// (from half the cap, haest's note that counts the streak ahead of it:
    /// the reminders due), or None: held until the human posts, or until a
    /// turn after the cap is raised or lifted ([`set_cap`](Self::set_cap)),
    /// which runs with what was held ahead of its `input`. A warning due goes
    /// to the notice.
    pub fn agent_turn(&mut self, input: impl Into<TurnInput>) -> Option<TurnInput> {
        let mut input = input.into();
        if self.cap > 0 && self.streak >= self.cap {
            if self.held.is_empty() {
                let text = format!(
                    "haest is holding messages from other conversations and its own background jobs: {} in a row ran with no message from you, the cap is {}. They are kept, not dropped -- post anything and they are delivered with it.",
                    counted(self.streak, "turn"),
                    self.cap
                );
                (self.notice)(&self.remedies.add_to(text, Limit::AgentTurns(self.cap)));
            }
            self.held.push(input);
            return None;
        }
        if !self.held.is_empty() {
            self.held.push(input);
            input = self.held.drain(..).flatten().collect();
        }
        self.streak += 1;
        self.thresholds.next_turn();
        let reading = Reading::new(Meter::Turns, f64::from(self.streak))
            .with_cap(f64::from(self.cap))
            .with_limit(Limit::AgentTurns(self.cap));
        let read = |m: Meter| (m == Meter::Turns).then_some(reading);
        for warning in self.thresholds.check(read, Action::Warn) {
            (self.notice)(&warning.remedied_text(&self.remedies));
        }
        let reminders = self.thresholds.check(read, Action::Remind);
        if reminders.is_empty() {
            return Some(input);
        }
        let said: Vec<String> = reminders.iter().map(Crossing::text).collect();
        let note = InputPart::Note(format!("[haest guard] {}", said.join(" ")));
        Some(std::iter::once(note).chain(input).collect())
    }
}

/// What a human's message took off an [`AgentTurnGate`]
/// ([`AgentTurnGate::take_for_human`]): the turns it held, and the count of
/// turns in a row the message ended. A host whose turn never read the
/// message hands it back ([`AgentTurnGate::give_back`]), once: it is not
/// `Clone`, so what it holds cannot be held twice.
#[derive(Debug, Default)]
#[must_use = "a message no turn read hands it back to the gate"]
pub struct Held {
    turns: Vec<TurnInput>,
    streak: u32,
}

/// The label over what the gate held, as the model reads it: haest's note
/// ahead of the held messages.
const HELD_LABEL: &str =
    "[Messages from other conversations that haest held until the human posted:]";

impl Held {
    /// Nothing was held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    /// What rides in ahead of the human's message: haest's note that says
    /// what follows, then each held part as it was held, each its own
    /// message. Empty when nothing was held.
    #[must_use]
    pub fn to_input(&self) -> TurnInput {
        if self.is_empty() {
            return TurnInput::new();
        }
        let held = self.turns.iter().flat_map(|t| t.parts().iter().cloned());
        std::iter::once(InputPart::Note(HELD_LABEL.into()))
            .chain(held)
            .collect()
    }
}

#[cfg(test)]
mod tests;
