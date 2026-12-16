//! A human turn `AnvilMod` framed for the model, as a human watching the
//! conversation reads it: what the human sent, never the lines that are for
//! the model.

use anvil_md::read_turn;
use haest::mods::__private::anvil::split_frame;

/// `input`, a turn that entered the conversation, as a watcher shows it.
/// A framed one: the words the human typed, then a line per block its
/// stamps answered (its id, and the sentence the stamp says), so a turn of
/// stamps only is the blocks it answered (§6.3); what followed the frame
/// (a later mod's rewrite) after that. Any other input as it is.
pub(crate) fn as_sent(input: &str) -> String {
    let Some((sent, after)) = split_frame(input) else {
        return input.to_owned();
    };
    let turn = read_turn(sent);
    let words = Some(turn.prose().to_owned()).filter(|w| !w.is_empty());
    let answered = turn.stamps().iter().map(|tag| match tag.body() {
        "" => format!("answered {}", tag.block()),
        said => format!("answered {}: {said}", tag.block()),
    });
    let lines: Vec<String> = words.into_iter().chain(answered).collect();
    format!("{}{after}", lines.join("\n"))
}

#[cfg(test)]
mod tests;
