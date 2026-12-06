//! The wait on an edit the API may reject: the history before it kept
//! until a call with it is answered.

use haest_core::{AssistantMessage, ErrorKind, Message, StopReason, testing::text_answer};

use super::{FileState, call, history, result};

fn refused(why: &str) -> AssistantMessage {
    let mut m = AssistantMessage::start("scripted", "m");
    m.stop_reason = StopReason::Error;
    m.error_kind = Some(ErrorKind::InvalidRequest);
    m.error_message = Some(why.into());
    m
}

/// The history from before an edit waits until a call with the edit is
/// answered; a call the API refuses as malformed gives it back with what
/// came since, and one that failed for another reason keeps it waiting.
#[test]
fn the_history_before_an_edit_waits_until_a_call_with_it_is_answered() {
    let before = history();
    let edited = vec![Message::user("the task"), call("A"), result("A")];
    let mut state = FileState::default();
    state.taken(&before, &edited);
    let mut later = edited.clone();
    later.push(Message::user("go on"));
    assert_eq!(
        (state.pending.as_ref()).and_then(|p| p.undone(&later)),
        Some([&before[..], &[Message::user("go on")]].concat())
    );

    let mut timed_out = refused("slow");
    timed_out.error_kind = Some(ErrorKind::Timeout);
    assert!(!state.answered(&timed_out), "not the edit's doing");
    assert!(state.answered(&refused("messages.0: bad")));
    let why = state.pending.as_ref().and_then(|p| p.rejected.clone());
    assert_eq!(why.as_deref(), Some("messages.0: bad"));

    let mut state = FileState::default();
    state.taken(&before, &edited);
    assert!(!state.answered(&text_answer("fine")));
    assert!(state.pending.is_none(), "answered: nothing waits");
}

/// A second edit taken while the first still waits goes back past both.
#[test]
fn an_edit_on_one_still_waiting_keeps_the_history_from_before_both() {
    let before = history();
    let first = vec![Message::user("the task"), call("A"), result("A")];
    let mut state = FileState::default();
    state.taken(&before, &first);
    let second = vec![call("A"), result("A")];
    state.taken(&first, &second);
    let undone = state.pending.as_ref().and_then(|p| p.undone(&second));
    assert_eq!(undone, Some(before));
}
