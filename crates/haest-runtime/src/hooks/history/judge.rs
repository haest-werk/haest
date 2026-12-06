//! What the history file holds, judged against main's history: the edit
//! the model made, taken, or why it was refused.

use haest_core::{
    __private::{check_pairs, put_back},
    Message,
};
use serde_json::Value;

use super::{FileState, Written, file_bytes, hash_of};

/// An edit taken: the history it makes, and how many messages the file
/// held before it (`from`) and after (`to`).
#[derive(Debug, PartialEq)]
pub(super) struct Taken {
    pub(super) history: Vec<Message>,
    pub(super) from: usize,
    pub(super) to: usize,
}

impl FileState {
    /// The file `read` (its bytes, or why they could not be read) against
    /// main's `history` now: None when there is nothing new, else the edit
    /// taken or why it was refused. What it judged is remembered, so the
    /// same is never judged twice.
    pub(super) fn judge(
        &mut self,
        read: Result<&[u8], &str>,
        history: &[Message],
    ) -> Option<Result<Taken, String>> {
        let written = self.written?;
        let seen = hash_of(read.unwrap_or_else(str::as_bytes));
        if seen == written.hash || self.seen == Some(seen) {
            return None;
        }
        self.seen = Some(seen);
        let judged = (read.map_err(str::to_string)).and_then(|b| edited(b, written, history));
        let (history, to) = match judged {
            Ok(taken) => taken,
            Err(why) => return Some(Err(why)),
        };
        // What the file now holds, in the form haest writes it.
        let hash = hash_of(&file_bytes(&history[..to]));
        self.written = Some(Written {
            hash,
            len: to,
            ..written
        });
        Some(Ok(Taken {
            history,
            from: written.len,
            to,
        }))
    }
}

/// The history the edit `bytes` makes, and how many messages the file held:
/// the file's messages (their media put back), then the ones added to
/// `history` since haest wrote it (the step's answer and its tool results).
/// Why not, when it is not `{"messages": [...]}`, the history was replaced
/// since (a compaction), a media part is no placeholder of media haest
/// holds (the session file holds media only where a message brought it),
/// or a provider would refuse it.
fn edited(
    bytes: &[u8],
    written: Written,
    history: &[Message],
) -> Result<(Vec<Message>, usize), String> {
    let mut file: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("it is not JSON ({e})"))?;
    let messages = (file.get_mut("messages").map(Value::take))
        .ok_or_else(|| "it has no \"messages\" list".to_string())?;
    let mut next: Vec<Message> = serde_json::from_value(messages)
        .map_err(|e| format!("its messages are not haest's ({e})"))?;
    let len = next.len();
    let unchanged = |head: &[Message]| hash_of(&file_bytes(head)) == written.hash;
    let tail = (history.get(written.len..))
        .filter(|_| unchanged(&history[..written.len]))
        .ok_or_else(|| "the conversation changed since the file was written".to_string())?;
    put_back(&mut next, history).map_err(|e| e.to_string())?;
    next.extend_from_slice(tail);
    let next = check_pairs(next).map_err(|e| e.to_string())?;
    Ok((next, len))
}
