//! THE PING-PONG GUARD. A turn another conversation or agent started -- or a
//! background job finishing -- is not a human deciding to spend. Two agents
//! that answer each other start turns forever, each one under the turn caps,
//! and so does a model that keeps starting jobs whose exit wakes it again -- so
//! the host counts the turns in a row with no human message between them. From
//! half the cap each turn's input carries a nudge with the count; at the cap
//! further messages are HELD -- kept, never dropped -- and ride in with the
//! human's next message.
//!
//! The host runs what reaches its [`crate::Inbox`] through [`AgentTurnGate::agent_turn`],
//! and the human's own messages through [`AgentTurnGate::human`].
//!
//! The gate is a threshold site ([`AgentTurnSite`]): the nudge is its default
//! threshold, and [`AgentTurnGate::with_thresholds`] changes it.

use std::fmt;

use haest_core::{
    remedy::{Limit, Remedies},
    threshold::{
        Action, Crossing, Mark, Meter, NUDGE_SHARE, Reading, Rearm, Site, Threshold, ThresholdRef,
        Thresholds, Watch,
    },
};

/// Checked by an [`AgentTurnGate`] at every turn no human started: reads
/// [`Meter::Turns`] (the turns in a row so far, this one included, against
/// the gate's cap), and reminds the model (in front of the turn's text) or
/// warns the human (the gate's notice).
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
/// use haest_tools::AgentTurnGate;
///
/// let mut gate = AgentTurnGate::new(4, |notice| eprintln!("{notice}"));
/// assert_eq!(gate.agent_turn("m1").as_deref(), Some("m1"));
/// // From half the cap a turn runs with a nudge in front of its text.
/// for m in ["m2", "m3", "m4"] {
///     let text = gate.agent_turn(m).ok_or("held too soon")?;
///     assert!(text != m && text.ends_with(m));
/// }
/// // At the cap it is held (and the human hears why, once).
/// assert_eq!(gate.agent_turn("m5"), None);
/// assert_eq!(gate.held(), 1);
/// // The human's next message carries what was held, and the count starts over.
/// let text = gate.human("what happened?");
/// assert!(text.contains("m5") && text.ends_with("what happened?"));
/// assert_eq!(gate.held(), 0);
/// assert_eq!(gate.agent_turn("m6").as_deref(), Some("m6"));
/// # Ok::<(), &str>(())
/// ```
pub struct AgentTurnGate {
    /// Turns in a row with no human message; 0 = no cap.
    cap: u32,
    /// The human must hear this (once per hold).
    notice: Box<dyn Fn(&str) + Send + Sync>,
    remedies: Remedies,
    streak: u32,
    held: Vec<String>,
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

    /// The human posted `text`: the streak ends, and anything held rides in
    /// ahead of their text. Returns the message to run.
    pub fn human(&mut self, text: &str) -> String {
        match self.take_for_human().ahead_of_human() {
            Some(ahead) => format!("{ahead}\n\n{text}"),
            None => text.to_string(),
        }
    }

    /// The human posted a message the host must pass on as it is (one it
    /// framed as data): the streak ends, as with [`human`](Self::human),
    /// and what was held comes back on its own, under the line that says
    /// what it is, for the host to put after that message. None when
    /// nothing was held.
    pub fn take_held(&mut self) -> Option<String> {
        self.take_for_human().after_human()
    }

    /// The human posted, for a host that may not get their message to the
    /// model (a stop first): the streak ends and what was held is taken, as
    /// with [`human`](Self::human), and both come back as they were taken.
    /// A turn that never read the message hands them back
    /// ([`give_back`](Self::give_back)); one that read it is done with them.
    pub fn take_for_human(&mut self) -> Held {
        Held {
            texts: std::mem::take(&mut self.held),
            streak: std::mem::take(&mut self.streak),
        }
    }

    /// `held` again, taken for a human's message no turn read: its texts
    /// held again, ahead of what was held since, and its streak back, with
    /// the turns counted since added: no human message came between them.
    pub fn give_back(&mut self, held: Held) {
        let Held { mut texts, streak } = held;
        texts.append(&mut self.held);
        self.held = texts;
        self.streak = self.streak.saturating_add(streak);
    }

    /// How many turns' texts it holds until the human posts: what closing
    /// the conversation now would drop. One text may carry several
    /// arrivals, as the host took them for one turn.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// A turn the human did not start. The text to run it with (from half the
    /// cap, with a nudge that counts the streak in front: the reminders due),
    /// or None: held until the human posts. A warning due goes to the notice.
    pub fn agent_turn(&mut self, text: &str) -> Option<String> {
        if self.cap > 0 && self.streak >= self.cap {
            if self.held.is_empty() {
                let text = format!(
                    "haest is holding messages from other conversations and its own background jobs: {} turns in a row ran with no message from you, the cap is {}. They are kept, not dropped -- post anything and they are delivered with it.",
                    self.streak, self.cap
                );
                (self.notice)(&self.remedies.add_to(text, Limit::AgentTurns(self.cap)));
            }
            self.held.push(text.to_string());
            return None;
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
            return Some(text.to_string());
        }
        let said: Vec<String> = reminders.iter().map(Crossing::text).collect();
        Some(format!("[haest guard] {}\n\n{text}", said.join(" ")))
    }
}

/// What a human's message took off an [`AgentTurnGate`]
/// ([`AgentTurnGate::take_for_human`]): the texts it held, and the count of
/// turns in a row the message ended. A host whose turn never read the
/// message hands it back ([`AgentTurnGate::give_back`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use = "a message no turn read hands it back to the gate"]
pub struct Held {
    texts: Vec<String>,
    streak: u32,
}

/// The label over what the gate held, as the model reads it.
const HELD_LABEL: &str =
    "[Messages from other conversations that haest held until the human posted:]";

impl Held {
    /// Nothing was held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// What rides in ahead of the human's text: what was held under its
    /// label, then the line that says the human's message follows, for the
    /// host to put before that text, a blank line between
    /// ([`AgentTurnGate::human`]). None when nothing was held.
    #[must_use]
    pub fn ahead_of_human(&self) -> Option<String> {
        let held = self.after_human()?;
        Some(format!("{held}\n\n[The human's message:]"))
    }

    /// What follows a human's message passed on as it is: what was held,
    /// under its label ([`AgentTurnGate::take_held`]). None when nothing
    /// was held.
    #[must_use]
    pub fn after_human(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        Some(format!("{HELD_LABEL}\n\n{}", self.texts.join("\n\n")))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    // Two agents answering each other start turns forever; the gate is what ends that.
    fn gate(cap: u32) -> (AgentTurnGate, Arc<Mutex<Vec<String>>>) {
        let notices = Arc::new(Mutex::new(Vec::new()));
        let into = notices.clone();
        let g = AgentTurnGate::new(cap, move |n| into.lock().unwrap().push(n.to_string()));
        (g, notices)
    }

    #[test]
    fn agent_turns_run_carry_a_nudge_from_half_the_cap_and_are_held_at_the_cap() {
        let (mut g, notices) = gate(4);
        assert_eq!(g.agent_turn("m1").as_deref(), Some("m1"));
        let nudged = g.agent_turn("m2").unwrap();
        assert!(nudged != "m2" && nudged.ends_with("m2"));
        assert!(nudged.contains("This is turn 2 in a row"), "{nudged}");
        assert!(nudged.contains("At 4 haest holds"), "{nudged}");
        assert!(g.agent_turn("m3").is_some());
        assert!(g.agent_turn("m4").is_some());
        assert_eq!(g.agent_turn("m5"), None);
        assert_eq!(g.agent_turn("m6"), None);
        assert_eq!(notices.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_hold_notice_ends_with_the_hosts_remedy_for_the_cap() {
        let (g, notices) = gate(1);
        // The closure itself, as every `with_*` setter takes the part.
        let mut g = g.with_remedies(|limit: Limit| {
            (limit == Limit::AgentTurns(1)).then(|| "RAISE-IT".to_string())
        });
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("m2"), None);
        assert!(notices.lock().unwrap()[0].ends_with(" RAISE-IT"));
    }

    #[test]
    fn the_human_posting_delivers_what_was_held_and_the_streak_starts_over() {
        let (mut g, _) = gate(1);
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("held-a"), None);
        assert_eq!(g.agent_turn("held-b"), None);
        let delivered = g.human("hello");
        for part in ["held-a", "held-b", "hello"] {
            assert!(delivered.contains(part));
        }
        assert!(g.agent_turn("m2").is_some());
        assert_eq!(g.human("again"), "again");
    }

    /// What `human` puts ahead of the text, on its own: the same message
    /// once the text follows, a blank line between; the streak starts over
    /// as `human` starts it.
    #[test]
    fn what_rides_ahead_of_the_human_is_humans_message_in_parts() {
        let (mut g, _) = gate(1);
        let (mut whole, _) = gate(1);
        for g in [&mut g, &mut whole] {
            g.agent_turn("m1");
            assert_eq!(g.agent_turn("held-a"), None);
        }
        let held = g.take_for_human();
        let ahead = held.ahead_of_human().expect("held-a rides ahead");
        assert_eq!(format!("{ahead}\n\nhello"), whole.human("hello"));
        assert!(g.agent_turn("m2").is_some(), "the streak started over");
        assert!(g.take_for_human().is_empty(), "nothing held");
    }

    /// Round 3 C2: a human's message no turn read hands back what it took:
    /// held again, ahead of what was held since, and the streak as it was,
    /// so the next arrival is held too and the next message carries all of
    /// it under one label.
    #[test]
    fn what_a_message_no_turn_read_took_goes_back_as_it_was() {
        let (mut g, notices) = gate(1);
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("held-a"), None);
        let took = g.take_for_human();
        g.give_back(took);
        assert_eq!(g.held(), 1);
        assert_eq!(g.agent_turn("held-b"), None, "the streak is back");
        assert_eq!(notices.lock().unwrap().len(), 1, "one notice per hold");
        let delivered = g.human("hello");
        let label = "haest held until the human posted";
        assert_eq!(delivered.matches(label).count(), 1, "{delivered}");
        let at = |t| delivered.find(t).unwrap();
        assert!(at("held-a") < at("held-b") && at("held-b") < at("hello"));
    }

    /// What was held, on its own, for a host that passes the human's text
    /// on as it is: the streak starts over as `human` starts it.
    #[test]
    fn taking_what_was_held_ends_the_streak_and_leaves_nothing_held() {
        let (mut g, _) = gate(1);
        assert_eq!(g.take_held(), None);
        g.agent_turn("m1");
        assert_eq!(g.agent_turn("held-a"), None);
        let held = g.take_held().unwrap();
        assert!(held.ends_with("\n\nheld-a"), "{held}");
        assert!(!held.contains("human's message"), "{held}");
        assert_eq!(g.take_held(), None);
        assert!(g.agent_turn("m2").is_some());
    }

    #[test]
    fn cap_zero_never_holds() {
        let (mut g, _) = gate(0);
        for i in 0..100 {
            let m = format!("m{i}");
            assert_eq!(g.agent_turn(&m), Some(m.clone()));
        }
    }
}
