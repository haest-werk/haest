//! Media held by name: a history kept for reading (haest-runtime's history
//! file for the model) or written again whole (the session file's `history`
//! record) holds each media part's data as a short placeholder that names it
//! ([`placeheld`]), and gets the data back from the media that already holds
//! it ([`put_back`]): megabytes of base64 are written once, in the message
//! that brought them.
//!
//! A placeholder is written down and read by later haests, so its hash is
//! [`hash64`]'s, the same in every build.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt,
};

use super::{media_of, media_of_mut};
use crate::{
    messages::{MediaPart, Message},
    stable_hash::hash64,
};

/// How every placeholder starts.
const PREFIX: &str = "<media ";
/// How every placeholder ends, after its size.
const SUFFIX: &str = " bytes, kept by haest>";

/// `message` with each media part's data a placeholder:
/// `<media 0123456789abcdef, 1234 bytes, kept by haest>`. The hash names
/// the data, the size tells a reader what it costs.
pub fn placeheld(message: &Message) -> Cow<'_, Message> {
    if media_of(message).is_empty() {
        return Cow::Borrowed(message);
    }
    let mut message = message.clone();
    for part in media_of_mut(&mut message) {
        part.data = placeholder(&part.data);
    }
    Cow::Owned(message)
}

/// A media part whose data is no placeholder of media held ([`put_back`]).
/// Its `Display` names the part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnheldMedia {
    /// The part's name.
    pub name: String,
}

impl fmt::Display for UnheldMedia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the media part {:?} is not a placeholder of media haest holds",
            self.name
        )
    }
}

impl std::error::Error for UnheldMedia {}

/// Every media part of `messages`, each a placeholder, given back the data it
/// names, from the media of `held`. Two held data with one hash (FNV-1a
/// holds off chance, not a crafted pair) give the first's: media the
/// conversation already holds either way.
///
/// # Errors
///
/// [`UnheldMedia`] for the first part that is no placeholder, or names data
/// `held` does not hold; `messages` may then be part way.
pub fn put_back<'a>(
    messages: &mut [Message],
    held: impl IntoIterator<Item = &'a Message>,
) -> Result<(), UnheldMedia> {
    let mut named = HashSet::new();
    let mut sizes = HashSet::new();
    for part in messages.iter().flat_map(media_of) {
        let size = size_named(&part.data).ok_or_else(|| unheld(part))?;
        sizes.insert(size);
        named.insert(part.data.clone());
    }
    if named.is_empty() {
        return Ok(());
    }
    // Hashed only where the size matches: a session holds megabytes of media.
    let mut kept: HashMap<String, &str> = HashMap::new();
    for part in held.into_iter().flat_map(media_of) {
        if sizes.contains(&size_of(&part.data)) {
            let name = placeholder(&part.data);
            if named.contains(&name) {
                kept.entry(name).or_insert(&part.data);
            }
        }
    }
    for part in messages.iter_mut().flat_map(media_of_mut) {
        let data = kept.get(&part.data).ok_or_else(|| unheld(part))?;
        part.data = (*data).to_string();
    }
    Ok(())
}

fn unheld(part: &MediaPart) -> UnheldMedia {
    UnheldMedia {
        name: part.name.clone(),
    }
}

/// The placeholder for the base64 `data`.
fn placeholder(data: &str) -> String {
    let hash = hash64(&[data.as_bytes()]);
    format!("{PREFIX}{hash:016x}, {}{SUFFIX}", size_of(data))
}

/// How many bytes the base64 `data` decodes to.
fn size_of(data: &str) -> usize {
    let padding = data.bytes().rev().take_while(|b| *b == b'=').count();
    (data.len() / 4 * 3).saturating_sub(padding)
}

/// The size the placeholder `text` names; None when it is none.
fn size_named(text: &str) -> Option<usize> {
    let rest = text.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let (_, size) = rest.split_once(", ")?;
    size.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::{MediaKind, UserMessage};

    fn with_media(data: &str, name: &str) -> Message {
        Message::User(UserMessage {
            content: "look".into(),
            media: vec![MediaPart {
                kind: MediaKind::Image,
                media_type: "image/png".into(),
                data: data.into(),
                name: name.into(),
            }],
            nudge: None,
        })
    }

    fn data_of(message: &Message) -> &str {
        &media_of(message)[0].data
    }

    /// Pinned: a session file names its media so, and a later haest must
    /// read the same name.
    #[test]
    fn a_placeholder_names_the_data_by_its_stable_hash_and_size() {
        let held = with_media("AAAA", "a.png");
        let placed = placeheld(&held);
        assert_eq!(
            data_of(&placed),
            format!(
                "<media {:016x}, 3 bytes, kept by haest>",
                hash64(&[b"AAAA"])
            )
        );
        assert_eq!(size_named(data_of(&placed)), Some(3));
        assert_eq!(size_of("AA=="), 1);
    }

    #[test]
    fn put_back_gives_each_placeholder_its_data() {
        let held = [with_media("AAAA", "a.png"), with_media("BBBBBBBB", "b.png")];
        let mut edit: Vec<Message> = held
            .iter()
            .rev()
            .map(|m| placeheld(m).into_owned())
            .collect();
        put_back(&mut edit, &held).unwrap();
        assert_eq!([data_of(&edit[0]), data_of(&edit[1])], ["BBBBBBBB", "AAAA"]);
    }

    #[test]
    fn data_that_is_no_placeholder_of_held_media_is_refused() {
        let held = [with_media("AAAA", "a.png")];
        let mut raw = vec![with_media("CCCC", "c.png")];
        let refused = put_back(&mut raw, &held).unwrap_err();
        assert_eq!(refused.name, "c.png");
        let mut gone = vec![placeheld(&with_media("CCCC", "c.png")).into_owned()];
        assert_eq!(put_back(&mut gone, &held).unwrap_err().name, "c.png");
    }
}
