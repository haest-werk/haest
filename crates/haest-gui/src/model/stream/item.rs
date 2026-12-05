//! What the stream's rows are: an [`Item`] and what it holds.

use serde_json::{Map, Value};

use super::TurnSummary;

/// How much a notice matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    /// Worth a muted line.
    Info,
    /// Something did not go as asked.
    Warning,
    /// Something failed.
    Error,
}

/// A tool call's state.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolStatus {
    /// It runs (or the model is still writing its input).
    Running,
    /// It answered; `ms` is None when the answer came from history.
    Done {
        /// How long it ran.
        ms: Option<u64>,
        /// It failed.
        error: bool,
    },
}

/// One tool call, as a card.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCard {
    /// The call's id, as the model and haest's frames name it.
    pub call_id: String,
    /// The tool's name as the model called it, as the views draw it
    /// (`approval_preview`).
    pub name: String,
    /// Its input, once the model finished writing it.
    pub input: Option<Map<String, Value>>,
    /// One line that says what the call does ([`input_preview`](super::input_preview)).
    pub preview: String,
    /// Where it is.
    pub status: ToolStatus,
    /// What the model reads back.
    pub result: Option<String>,
    /// The tool's own title for the finished call, when it has one, as the
    /// views draw it (`approval_preview`).
    pub title: Option<String>,
    /// Which batch of the turn it ran in, and its place in that batch.
    pub batch: usize,
    /// How many calls that batch has.
    pub batch_size: usize,
}

/// A subagent started or stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentPhase {
    /// It runs.
    Started,
    /// It finished its work.
    Finished,
    /// It stopped before finishing.
    StoppedEarly,
}

/// What an item is.
#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    /// The input that started or steered a turn.
    User {
        /// What was sent.
        text: String,
    },
    /// The model's text.
    Answer {
        /// The text so far, markdown.
        text: String,
        /// Still streaming.
        live: bool,
    },
    /// The model's reasoning.
    Thinking {
        /// The text so far.
        text: String,
        /// Still streaming.
        live: bool,
    },
    /// A tool call.
    Tool(ToolCard),
    /// haest's own line, or one the window adds.
    Notice {
        /// How much it matters.
        level: NoticeLevel,
        /// The line.
        text: String,
    },
    /// The guard's nudge to the model.
    Guard {
        /// The nudge.
        text: String,
    },
    /// A subagent started or stopped.
    Agent {
        /// Its id.
        id: String,
        /// Its address.
        name: String,
        /// What it was asked to do.
        description: String,
        /// Where it is.
        phase: AgentPhase,
    },
    /// The turn ended.
    TurnEnd(TurnSummary),
    /// Frames were lost; what is above came from `history`.
    Lost {
        /// How many, when the haest said.
        missed: Option<u64>,
        /// `history` has answered.
        caught_up: bool,
    },
}

/// One row of the stream. `uid` names it for as long as it lives (element
/// ids, a reader's open/closed choice); `rev` changes whenever it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Its name for as long as it lives.
    pub uid: u64,
    /// Changes whenever it does.
    pub rev: u64,
    /// What it is.
    pub kind: ItemKind,
}
