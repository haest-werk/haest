//! An ask waiting for a human, and the tool call it holds up.

use haest::wire::{Answer, AskKind};

/// Which ask: a peer answers an approval ask; a terminal ask is answered on
/// that haest's own terminal (haest-gui only shows it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskId {
    /// An approval ask, by the number haest gave it.
    Approval(u64),
    /// A terminal's question, by the seq of the frame that asked it.
    Terminal(u64),
}

/// One ask waiting for a human. Its text is as the views draw it, through
/// [`approval_preview`]: each part may hold the command, so its padding is
/// counted. haest-gui makes it from the frames: more fields may come.
///
/// [`approval_preview`]: haest::mods::approval_preview
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Ask {
    /// Which ask.
    pub id: AskId,
    /// The tool that asks (empty for a terminal's own question).
    pub tool_name: String,
    /// The tool call it holds up, when the haest names it.
    pub tool_call_id: Option<String>,
    /// The agent whose call that is: [`MAIN`], or a subagent's id (as
    /// [`SessionModel::streams`] are keyed). Two agents' calls may share an
    /// id (a provider that numbers its calls per answer gives every answer
    /// `call_0`), so the ask holds the call of this agent alone.
    ///
    /// [`MAIN`]: crate::model::MAIN
    /// [`SessionModel::streams`]: super::SessionModel::streams
    pub agent: String,
    /// Why it asks, in haest's words (a terminal's own question whole).
    pub description: String,
    /// The call's input, as the human should see it (a command whole).
    pub preview: String,
    /// What "always" would allow from now on, when it can.
    pub key: Option<String>,
    /// When it arrived, ms since the epoch.
    pub arrived_ts: u64,
    /// The haest asks the same at its own terminal: the first answer counts.
    pub at_terminal: bool,
    /// What it asks: an approval (`Permission`), or a terminal's question
    /// that warns of nothing (`Question`, an ANVIL block's).
    pub kind: AskKind,
    /// The answer haest-gui sent, while the haest has not confirmed it.
    pub answering: Option<Answer>,
}

/// A tool call as an ask names it: whose it is and its id. Two agents'
/// calls may share an id (a provider that numbers its calls per answer
/// gives every answer `call_0`), so the agent is part of the key. Its
/// fields are named where it is made, so the two cannot change places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CallKey<'a> {
    /// The agent whose call it is: [`MAIN`], or a subagent's id (as
    /// [`SessionModel::streams`] are keyed).
    ///
    /// [`MAIN`]: crate::model::MAIN
    /// [`SessionModel::streams`]: super::SessionModel::streams
    pub agent: &'a str,
    /// The call's id, as the model and haest's frames name it.
    pub call_id: &'a str,
}
