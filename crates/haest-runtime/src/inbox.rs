//! The inbox: [`inbox`] makes its two ends, the [`InboxSender`] the jobs and
//! the subagents submit to and the [`InboxQueue`] the turns take from.

#[cfg_attr(
    not(any(feature = "automations", feature = "session", test)),
    expect(dead_code, reason = "only automations and a session's loops post")
)]
mod letters;

use std::{collections::VecDeque, fmt};

use haest_core::{AgentControl, InputPart, TurnInput};
use haest_mods::__private::anvil::claims_an_answer;
use haest_tools::{AgentTurnGate, Inbox};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

#[cfg(feature = "automations")]
pub(crate) use self::letters::Letter;
pub(crate) use self::letters::Letters;
use crate::{RuntimeHooks, main_input::MainInput};

/// The sending end the jobs and the subagent hub hold: queues, and tells the human.
///
/// Its [`Inbox::submit`] queues the text for main and shows the human its
/// first line, cut short ([`Ui::arrival`](crate::Ui::arrival)). Made by
/// [`inbox`]; clones send to the same queue.
#[derive(Clone)]
pub(crate) struct InboxSender {
    tx: UnboundedSender<String>,
    hooks: RuntimeHooks,
    letters: Letters,
}

/// The first line of a message from someone other than the human that
/// reads like their ANVIL answer ([`says_whose`]).
pub(crate) const NOT_THE_HUMANS: &str =
    "[A message from another program or agent, not from the human:]";

/// `input`, from someone other than the human, each message that reads
/// like the human's ANVIL answer (another program sent the mod's frame, or
/// a stamp, anywhere in it) opening with a line that says whose it is: the
/// frame tells the model the human entered what is inside. The line is in
/// the message, so nothing (a compaction, a rewind) parts it from what it
/// is about, and a frame it opens with is no answer of the human's
/// (`unframed` reads only a frame a message opens with). A message that
/// opens with the line already keeps it once.
pub(crate) fn says_whose(input: TurnInput) -> TurnInput {
    input.into_iter().map(whose_part).collect()
}

/// [`says_whose`] for one part.
pub(crate) fn whose_part(part: InputPart) -> InputPart {
    match part {
        InputPart::Message(text)
            if claims_an_answer(&text) && !text.starts_with(NOT_THE_HUMANS) =>
        {
            InputPart::Message(format!("{NOT_THE_HUMANS}\n\n{text}"))
        }
        part => part,
    }
}

/// What the human sees of an arrival: the first line of a notice's summary
/// (a job's command can run over lines), else its own first line; cut short.
fn headline(text: &str) -> String {
    let summary = haest_core::__private::summary_of(text);
    let text = summary.as_deref().unwrap_or(text);
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut head: String = line.chars().take(120).collect();
    if head.len() < line.len() {
        head.push_str("...");
    }
    head
}

impl Inbox for InboxSender {
    fn submit(&self, text: String) {
        self.hooks.ui().arrival(&headline(&text));
        let _ = self.tx.send(text);
    }
}

impl InboxSender {
    /// `text` is `from`'s, who can take it back from now on until a turn
    /// read it: said before it is [`submit`](Inbox::submit)ted.
    #[cfg(any(feature = "session", test))]
    pub(crate) fn sign(&self, from: &str, text: &str) {
        self.letters.post(from, text);
    }

    /// Whether a text of `from`'s waits for a turn to read it.
    #[cfg(any(feature = "session", test))]
    pub(crate) fn waits(&self, from: &str) -> bool {
        self.letters.waits(from)
    }

    /// [`take_back`](Self::take_back) for everybody whose name starts so.
    pub(crate) fn take_back_all(&self, from: &str) {
        self.letters.take_back(|kept| kept.starts_with(from));
    }

    /// [`submit`](Inbox::submit) `text` of `from`'s, to follow: the sender learns when a turn read
    /// it, and dropping what this returns takes it back.
    #[cfg(feature = "automations")]
    pub(crate) fn follow(&self, from: &str, text: String) -> Letter {
        let letter = self.letters.follow(from, &text);
        self.submit(text);
        letter
    }

    /// Take back every text of `from`'s that no turn read.
    pub(crate) fn take_back(&self, from: &str) {
        self.letters.take_back(|kept| kept == from);
    }

    /// Whose texts the running turn read ([`follow`](Self::follow)).
    #[cfg(feature = "automations")]
    pub(crate) fn reading(&self) -> Vec<String> {
        self.letters.reading()
    }

    /// A turn of main's ended and cost `usd`: whoever follows what it read
    /// hears so.
    #[cfg(feature = "automations")]
    pub(crate) fn turn_over(&self, usd: f64) {
        self.letters.turn_over(usd);
    }
}

/// The conversation's inbox, the end its turns take from, with the gate every
/// turn the human did not start passes ([`Runtime::inbox`](crate::Runtime::inbox)).
///
/// It holds the turns the human did not start: a background job that exited,
/// a subagent's message for main, a background subagent's answer. For a
/// terminal:
///   - while a turn runs, what arrives is steered into it (read at its next step);
///   - what that turn left unread, and what arrived after it, run as the NEXT
///     turn -- one at a time, never two at once, each arrival its own message
///     -- through the ping-pong gate (the `max_agent_turns` setting); held
///     items ride in ahead of the human's next message, each its own;
///   - nothing is dropped: an item waits here until a turn takes it.
///
/// A host decides whether one runs while its prompt is open: haest-cli's
/// prompt, the line editor's or the TUI pane's, gives way to it by default
/// and opens again after it on what was typed (the `wake_on_arrival`
/// setting); with that off, the [`Ui`](crate::Ui) announces it and the
/// host runs it when the prompt returns.
///
/// [`Runtime`](crate::Runtime)'s turn methods read it for the host. A host
/// that runs its own loop reads it two ways: while a turn runs,
/// [`arrival`](Self::arrival) gives each item as it comes, to steer into the
/// turn; between turns, [`take`](Self::take) gives everything waiting as one
/// turn's input, to run through [`agent_turn`](Self::agent_turn). The human's
/// own text goes through [`human`](Self::human), which ends the gate's count.
pub struct InboxQueue {
    rx: UnboundedReceiver<String>,
    /// Received while no turn ran, not yet taken (print mode's wait).
    ready: VecDeque<String>,
    gate: AgentTurnGate,
    letters: Letters,
    /// Where the human's own cap on the gate is read (`/budget agent-turns`),
    /// and the setting's, in force without one. None: the gate's stays.
    cap: Option<(RuntimeHooks, u32)>,
}

/// How many wait, and the gate.
impl fmt::Debug for InboxQueue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboxQueue")
            .field("waiting", &self.waiting())
            .field("gate", &self.gate)
            .finish_non_exhaustive()
    }
}

/// The conversation's inbox: the [`InboxSender`] the jobs and the subagents
/// submit to, and the [`InboxQueue`] the turns take from.
///
/// `max_agent_turns` is the gate's cap: turns in a row with no message from
/// the human before the rest are held (0 = no cap), unless the human sets
/// another (`/budget agent-turns`). The human hears through
/// `hooks` when the gate starts holding.
pub(crate) fn inbox(hooks: &RuntimeHooks, max_agent_turns: u32) -> (InboxSender, InboxQueue) {
    let (tx, rx) = unbounded_channel();
    let notice = hooks.clone();
    let gate = AgentTurnGate::new(max_agent_turns, move |text| notice.warn(text))
        .with_remedies(hooks.remedies());
    let letters = Letters::default();
    let sender = InboxSender {
        tx,
        hooks: hooks.clone(),
        letters: letters.clone(),
    };
    let queue = InboxQueue {
        cap: Some((hooks.clone(), max_agent_turns)),
        letters,
        ..InboxQueue::new(rx, gate)
    };
    (sender, queue)
}

impl InboxQueue {
    /// A queue over `rx` with `gate`; [`inbox`] makes one with its sender.
    pub(crate) fn new(rx: UnboundedReceiver<String>, gate: AgentTurnGate) -> Self {
        Self {
            rx,
            ready: VecDeque::new(),
            gate,
            letters: Letters::default(),
            cap: None,
        }
    }

    /// The human posted: the gate's count starts over, and anything it held
    /// rides in ahead of their message, each held arrival its own message
    /// under haest's note that says what it is. Returns the input to run
    /// the turn with: the human's message last, holding `text` alone.
    ///
    /// A turn the ANVIL mod framed (it carries a stamp) is the human's
    /// message too: its frame holds the human's text alone, since it tells
    /// the model that is what they entered (the spec's section 8.1).
    pub fn human(&mut self, text: &str) -> TurnInput {
        self.human_input(text).into_input()
    }

    /// [`human`](Self::human), keeping what the gate held: a turn that
    /// does not read it hands that back ([`give_back`](Self::give_back))
    /// and leaves the human's text to the caller.
    pub(crate) fn human_input(&mut self, text: &str) -> MainInput {
        self.gate.retain(|held| self.letters.wanted(held.text()));
        MainInput::human(text, self.gate.take_for_human())
    }

    /// What the gate held for a human's turn that never read its input,
    /// held again as it was ([`AgentTurnGate::give_back`]): it rides in
    /// with the human's next turn, and the count of turns in a row goes on.
    pub(crate) fn give_back(&mut self, input: MainInput) {
        self.gate.give_back(input.held());
    }

    /// A turn the human did not start, on `input`: the input to run it
    /// with, or None (held until the human posts). From half the cap on, it
    /// opens with haest's note on how many such turns ran in a row.
    ///
    /// The cap is the human's as it is now (`/budget agent-turns`), else the
    /// `max_agent_turns` setting's. Once it is raised or lifted, what was
    /// held runs ahead of `input`.
    ///
    /// A message that reads like the human's ANVIL answer (another program
    /// sent the mod's frame, or a stamp, anywhere in it) opens with a line
    /// that says it is not the human's: the frame tells the model the human
    /// entered what is inside.
    pub fn agent_turn(&mut self, input: impl Into<TurnInput>) -> Option<TurnInput> {
        if let Some((hooks, setting)) = &self.cap {
            let cap = hooks.human_caps().agent_turns.unwrap_or(*setting);
            self.gate.set_cap(cap);
        }
        self.gate.retain(|held| self.letters.wanted(held.text()));
        Some(says_whose(self.gate.agent_turn(input)?))
    }

    /// The next arrival (a turn running steers it in): what [`wait`](Self::wait)
    /// kept first, else the next item to come. Waits until there is one; None
    /// only once every sender is gone.
    ///
    /// Cancel-safe: in a `select!` beside the running turn, an item is never
    /// lost when the turn's branch wins.
    pub async fn arrival(&mut self) -> Option<String> {
        loop {
            let text = match self.ready.pop_front() {
                Some(text) => text,
                None => self.rx.recv().await?,
            };
            if self.letters.wanted(&text) {
                return Some(text);
            }
        }
    }

    /// `text`, an [`arrival`](Self::arrival), into the turn `control` runs.
    pub(crate) fn steer(&self, control: &AgentControl, text: String) {
        let part = whose_part(InputPart::Message(text));
        let id = control.steer(part.clone());
        self.letters.steered(part.text(), control, id);
    }

    /// Who follows the texts it holds, for the turn that reads them.
    pub(crate) fn letters(&self) -> Letters {
        self.letters.clone()
    }

    /// Wait until an arrival waits for [`Self::take`]: how a host with no
    /// turn running (print mode, waiting on a background subagent) sleeps
    /// until there is work. Returns at once when one already waits.
    /// Cancel-safe, as [`arrival`](Self::arrival).
    ///
    /// Returns false once every sender is gone and nothing waits: nothing
    /// will ever arrive.
    pub async fn wait(&mut self) -> bool {
        if !self.ready.is_empty() {
            return true;
        }
        let text = self.arrival().await;
        self.ready.extend(text);
        !self.ready.is_empty()
    }

    /// Everything waiting, oldest first, as one turn's input, each item
    /// its own message: what the last turn left unread, then what arrived
    /// since. None when nothing waits.
    ///
    /// `control` is the main agent's ([`Agent::control`](haest_core::Agent::control)):
    /// its queue holds what was steered into the last turn and not read. Run
    /// the input through [`agent_turn`](Self::agent_turn) before the turn.
    pub fn take(&mut self, control: &AgentControl) -> Option<TurnInput> {
        let steered = control.take_queued().unwrap_or_default();
        let new = std::iter::from_fn(|| self.rx.try_recv().ok());
        let arrived = self.ready.drain(..).chain(new).map(InputPart::Message);
        let input: TurnInput = (steered.into_iter().chain(arrived))
            .filter(|part| self.letters.wanted(part.text()))
            .collect();
        (!input.is_empty()).then_some(input)
    }

    /// Items that arrived and wait for a turn (not counting a turn's unread steers).
    pub fn waiting(&self) -> usize {
        self.ready.len() + self.rx.len()
    }

    /// What the gate holds until the human posts
    /// ([`AgentTurnGate::held`]): it runs with their next turn.
    #[cfg(any(feature = "session", test))]
    pub(crate) fn held(&self) -> usize {
        self.gate.held()
    }
}

#[cfg(test)]
mod tests;
