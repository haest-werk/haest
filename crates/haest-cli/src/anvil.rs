//! ANVIL blocks in the model's answer (the `anvil` setting, `AnvilMod`):
//! drawn where the answer is drawn as markdown, and, in the interactive
//! REPL, asked at the terminal once the turn has ended, the answers sent
//! back as the next user turn, one `<stamp>` per block.
//!
//! The seam, for any front end (the terminal here, a TUI too):
//!
//! - [`draw`]: an ```` ```anvil ```` fence's text as styled lines at a width
//!   (the markdown renderer's [`Line`](crate::markdown::Line)s). Markdown's
//!   fence hook calls it for a closed fence, and for one the answer cut off.
//!   A fence that is still streaming is held until it closes (a terminal
//!   cannot take a drawn line back): never drawn as answerable.
//! - [`Questions::due`]: the blocks to ask once a turn has ended, read from
//!   the conversation's history (closed fences of the kinds asked, each id
//!   once, none a `<stamp>` already answered).
//! - [`Question`](question::Question): one block asked a line at a time
//!   (what to ask now, what a typed line does to it), every answer checked
//!   by the crate that writes the stamp. No terminal in it.
//! - [`ask`]: this terminal's driver, run by the REPL between a turn's end
//!   and its prompt. Its stamps go as one human turn.
//! - [`as_sent`]: a human turn as a watcher shows it, the frame `AnvilMod`
//!   put around one that carries stamps taken off and each stamp a line.
//!
//! `haest attach` draws the blocks and asks none (`asks_anything` says
//! when it tells the human so); `--json` and `--stdio` never ask. `-p`
//! without `--json`, `haest acp` and a background session with no broker
//! link that answers asks have the mod off: no block taught, no stamp
//! framed ([`Front::anvil`](crate::front::Front::anvil)).

mod draw;
mod open;
mod question;
mod terminal;
mod turn;
mod words;

#[cfg(feature = "daemon")]
pub(crate) use self::open::asks_anything;
pub(crate) use self::{
    draw::draw,
    open::Questions,
    terminal::{Then, ask, questions},
    turn::as_sent,
};

#[cfg(test)]
pub(crate) mod tests;
