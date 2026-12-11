//! What waits for a turn, read at once: everything a snapshot counts
//! (`Snapshot::queued`, `inputs`, `held`), what the conversation would
//! drop if it closed now, and the first of its texts
//! (`Snapshot::waiting`).

use std::collections::VecDeque;

use haest_core::AgentControl;

use super::{Command, Waiter};
use crate::{Driven, Input};

/// How many texts of what waits a snapshot carries.
const SHOWN: usize = 5;

/// How many chars of each a snapshot carries: a host shows one row of it.
const SHOWN_CHARS: usize = 200;

/// What waits, counted and listed: the inputs sent for a turn
/// (`Snapshot::inputs`), what waits inside the conversation, and the
/// first [`SHOWN`] texts (the steered first - they are read at the
/// turn's next step, before anything held for its end - then the
/// queue's, then the deferred), each cut to [`SHOWN_CHARS`].
#[derive(Debug)]
pub(super) struct Waits {
    /// The inputs sent for a turn: those queued, and those sent while a
    /// host's job ran (they wait for its end).
    pub(super) inputs: usize,
    /// Everything that waits inside the conversation: what arrived for a
    /// turn nobody asked for, and the steering counted in `texts`.
    pub(super) waiting: usize,
    /// Of `waiting`, what a gate holds for a person's next turn.
    pub(super) held: usize,
    /// The first [`SHOWN`] texts of what waits, steered first.
    pub(super) texts: Vec<String>,
}

/// What waits inside the conversation, read at once: everything
/// ([`Driven::waiting`]), of it what a gate holds for a person's next turn
/// ([`Driven::held`]), and the steering its control holds (counted in
/// `waiting`, its texts in `texts`).
#[derive(Debug)]
pub(super) struct Inside {
    waiting: usize,
    held: usize,
    steered: usize,
    /// The steering its control holds, oldest first.
    texts: Vec<String>,
}

impl Inside {
    pub(super) fn of(driven: &impl Driven) -> Self {
        let control = driven.control();
        Self {
            waiting: driven.waiting(),
            held: driven.held(),
            steered: control.queued(),
            texts: steered_texts(&control),
        }
    }

    /// While a turn has the conversation (it cannot be asked then): as
    /// read when the turn began, but the control's steering read from
    /// `control` now, and `rewriting` inputs more on their way into the
    /// turn. Steering lands at the turn's next step, so this changes
    /// during it.
    pub(super) fn steering_now(&self, control: &AgentControl, rewriting: usize) -> Self {
        let steered = control.queued();
        Self {
            waiting: self.waiting.saturating_sub(self.steered) + steered + rewriting,
            held: self.held,
            steered,
            texts: steered_texts(control),
        }
    }
}

/// The control's steered texts, cut to what a snapshot carries: more are
/// counted in `waiting`, never listed past [`SHOWN`].
fn steered_texts(control: &AgentControl) -> Vec<String> {
    let mut texts = control.queued_texts();
    texts.truncate(SHOWN);
    texts
}

/// What waits: the inputs in `queue` and `deferred`, and `inside`.
pub(super) fn waits<D>(
    queue: &VecDeque<(Input, Vec<Waiter>)>,
    deferred: &VecDeque<Command<D>>,
    inside: &Inside,
) -> Waits {
    let sent: Vec<&Input> = deferred
        .iter()
        .filter_map(|cmd| match cmd {
            Command::Submit { input, .. } => Some(input),
            _ => None,
        })
        .collect();
    let inputs = queue.len() + sent.len();
    let texts = inside
        .texts
        .iter()
        .chain(queue.iter().map(|(input, _)| &input.text))
        .chain(sent.iter().map(|input| &input.text))
        .take(SHOWN)
        .map(|text| text.chars().take(SHOWN_CHARS).collect())
        .collect();
    Waits {
        inputs,
        waiting: inside.waiting,
        held: inside.held,
        texts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue_of(texts: &[&str]) -> VecDeque<(Input, Vec<Waiter>)> {
        texts
            .iter()
            .map(|t| (Input::human(*t), Vec::new()))
            .collect()
    }

    fn deferred_of(texts: &[&str]) -> VecDeque<Command<()>> {
        texts
            .iter()
            .map(|t| Command::Submit {
                input: Input::human(*t),
                done: None,
            })
            .collect()
    }

    fn inside(waiting: usize, held: usize, steered_texts: &[&str]) -> Inside {
        Inside {
            waiting,
            held,
            steered: steered_texts.len(),
            texts: steered_texts.iter().map(|t| (*t).to_owned()).collect(),
        }
    }

    /// Texts list steered first (read at the next step), then the queue's,
    /// then the deferred, capped at [`SHOWN`]; counts pass through.
    #[test]
    fn texts_are_steered_then_queued_then_deferred_capped() {
        let waits = waits(
            &queue_of(&["q1"]),
            &deferred_of(&["d1", "d2", "d3", "d4"]),
            &inside(3, 1, &["s1", "s2"]),
        );
        assert_eq!(waits.texts, ["s1", "s2", "q1", "d1", "d2"]);
        assert_eq!(waits.inputs, 5, "queue + deferred");
        assert_eq!(waits.waiting, 3);
        assert_eq!(waits.held, 1);
    }

    /// Each listed text is cut to [`SHOWN_CHARS`] chars, on a char
    /// boundary however many bytes a char takes.
    #[test]
    fn a_listed_text_is_cut_to_shown_chars() {
        let long = "é".repeat(205);
        let waits = waits(
            &queue_of(&[&long]),
            &VecDeque::<Command<()>>::new(),
            &inside(0, 0, &[]),
        );
        assert_eq!(waits.texts.len(), 1);
        assert_eq!(waits.texts[0].chars().count(), SHOWN_CHARS);
    }
}
