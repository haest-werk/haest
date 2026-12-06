//! Media in the history file: an image or a document is megabytes of
//! base64 the model has no use for in a file it edits, so each part's data
//! is written as a short placeholder that names it, and put back from the
//! history when an edit keeps it.

use std::{borrow::Cow, collections::HashMap};

use haest_core::messages::{MediaPart, Message};

use super::hash_of;

/// How every placeholder starts.
const PREFIX: &str = "<media ";

/// `message` as the file holds it: each media part's data a placeholder.
pub(super) fn placeheld(message: &Message) -> Cow<'_, Message> {
    if media(message).is_empty() {
        return Cow::Borrowed(message);
    }
    let mut message = message.clone();
    for part in media_mut(&mut message) {
        part.data = placeholder(&part.data);
    }
    Cow::Owned(message)
}

/// `<media 0123456789abcdef, 1234 bytes, kept by haest>` for the base64
/// `data`: the hash names it, the size tells the model what it costs.
fn placeholder(data: &str) -> String {
    let padding = data.bytes().rev().take_while(|b| *b == b'=').count();
    let bytes = (data.len() / 4 * 3).saturating_sub(padding);
    format!(
        "{PREFIX}{:016x}, {bytes} bytes, kept by haest>",
        hash_of(data.as_bytes())
    )
}

/// Every placeholder in `edit` given back the data it names, from the
/// media in `history`. Data that is no placeholder stays as the model
/// wrote it. Why not, when a placeholder names nothing `history` holds.
pub(super) fn put_back(edit: &mut [Message], history: &[Message]) -> Result<(), String> {
    if edit.iter().all(|m| media(m).is_empty()) {
        return Ok(());
    }
    let kept: HashMap<String, &str> = (history.iter().flat_map(media))
        .map(|part| (placeholder(&part.data), part.data.as_str()))
        .collect();
    for part in edit.iter_mut().flat_map(media_mut) {
        if let Some(data) = kept.get(&part.data) {
            part.data = (*data).to_string();
        } else if part.data.starts_with(PREFIX) {
            return Err(format!(
                "the media part {:?} names media haest does not hold",
                part.name
            ));
        }
    }
    Ok(())
}

fn media(message: &Message) -> &[MediaPart] {
    match message {
        Message::User(u) => &u.media,
        Message::Tool(t) => &t.media,
        _ => &[],
    }
}

fn media_mut(message: &mut Message) -> &mut [MediaPart] {
    match message {
        Message::User(u) => &mut u.media,
        Message::Tool(t) => &mut t.media,
        _ => &mut [],
    }
}
