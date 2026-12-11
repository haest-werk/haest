//! What the next read opens on besides the line a read gave way on: texts
//! the conversation gave back unread, in front, in the order sent, and
//! lines typed ahead that a Ctrl+C gave back, after (T57).

use std::sync::Mutex;

use haest::wire::GivenBack;

/// The line the next read opens on, and the cursor's byte in it.
pub(super) type Kept = Mutex<Option<(String, usize)>>;

/// `text`, sent as the `sent`th turn and given back unread, opens the next
/// read: in front of what `kept` holds, among the texts given back before
/// it in the order sent (`given_back`), the cursor where that left it.
pub(super) fn given_back_into(kept: &Kept, given_back: &Mutex<GivenBack>, sent: u64, text: &str) {
    let mut kept = kept.lock().unwrap();
    let (mut line, mut cursor) = kept.take().unwrap_or_default();
    let (at, put) = given_back.lock().unwrap().place(&line, sent, text);
    line.insert_str(at, &put);
    if cursor >= at {
        cursor += put.len();
    }
    *kept = (!line.is_empty()).then_some((line, cursor));
}

/// `text` typed ahead and given back by a Ctrl+C
/// ([`TypedAhead`](super::typed_ahead::TypedAhead)) opens the next read
/// after what `kept` holds (typed later, it comes after), the cursor at its
/// end.
pub(super) fn typed_ahead_into(kept: &Kept, text: &str) {
    let mut kept = kept.lock().unwrap();
    let line = match kept.take() {
        Some((line, _)) if !line.is_empty() => [line.as_str(), text].join(GivenBack::BETWEEN),
        _ => text.to_owned(),
    };
    let at = line.len();
    *kept = Some((line, at));
}
