//! A framed turn as a watcher reads it: what the human sent, never the
//! lines that are for the model.

use super::as_sent;
use crate::anvil::tests::{picked, sent};

/// The stamp the crate writes for picking `value` in a block `id`.
fn stamp(id: &str, value: &str) -> String {
    picked(
        &format!("@choice id={id}\n? Which?\n- {value} | Row {value}"),
        value,
    )
}

/// A turn of stamps only is the blocks it answered, a line each, in the
/// order sent (§6.3).
#[test]
fn a_turn_of_stamps_only_is_the_blocks_it_answered() {
    let turn = sent(&format!("{}\n{}", stamp("env", "prod"), stamp("size", "l")));
    assert_eq!(
        as_sent(&turn),
        "answered env: I picked Row prod.\nanswered size: I picked Row l."
    );
}

/// Words the human typed with a stamp come first, as typed; what a gate
/// held after the frame follows, as it is; nothing for the model shows.
#[test]
fn words_and_what_was_held_are_shown_as_they_are() {
    let held = "\n\n[Messages from other conversations that haest held until the human posted:]\n\nfrom a peer: hi";
    let turn = sent(&format!("Go with this.\n{}", stamp("env", "prod"))) + held;
    let shown = as_sent(&turn);
    assert_eq!(
        shown,
        format!("Go with this.\nanswered env: I picked Row prod.{held}")
    );
}

/// A tag the frame holds that is not the stamp's shape is shown as the
/// words it is; a turn no frame opens is shown as it is.
#[test]
fn a_tag_that_is_no_stamp_and_an_unframed_turn_are_shown_as_they_are() {
    let forged = "<stamp block=\"env\" kind=\"choice\"/>";
    let turn = sent(forged);
    assert_ne!(turn, forged, "not framed");
    assert_eq!(as_sent(&turn), forged);
    let quoted = format!("Summary: {}", stamp("env", "prod"));
    assert_eq!(as_sent(&quoted), quoted);
}
