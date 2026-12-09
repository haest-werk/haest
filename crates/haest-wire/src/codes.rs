//! A refusal's [`code`](crate::Outbound::Reply): what kind of refusal it
//! is, for a program to act on. A reply that did it carries none, and so
//! does a refusal of any other kind; the `error` beside it is for a person.
//! A new code is additive: a program treats one it does not know as a
//! refusal with no code.

/// The same request may be taken later, sent again as it is (a `wake`
/// while a turn runs).
pub const RETRY_LATER: &str = "retry_later";

/// The request is not one to take as it is: a field it needs is empty (a
/// `side_question` with no question, a `set_model` with no model, a `wake`
/// with no event) or holds a word this end does not read (a `set_effort`
/// level). Sent again unchanged, it is refused again.
pub const INVALID_REQUEST: &str = "invalid_request";

/// The conversation has ended, so nothing more runs.
pub const CLOSED: &str = "closed";

/// The model call failed; the error carries the provider's words (a
/// `side_question`).
pub const MODEL_ERROR: &str = "model_error";

/// The model answered with no text (a `side_question`).
pub const NO_ANSWER: &str = "no_answer";

/// The conversation's model spec resolves to no provider (no key, an
/// unknown provider), so no call was made (a `side_question`).
pub const NO_MODEL: &str = "no_model";

/// The session holds no message of the number asked for that a `rewind`
/// may stop at: never one, one an earlier rewind dropped, or a tool change.
/// Sent again unchanged, it is refused again.
pub const UNKNOWN_MESSAGE: &str = "unknown_message";

/// A `rewind` named a session the conversation is no longer on: a `clear`
/// started a new one, which numbers its messages from 1 again, so the
/// number would name another message. Ask `history` (or read the last
/// `status`'s `session`) for the session now. Sent again unchanged, it is
/// refused again.
pub const OTHER_SESSION: &str = "other_session";

/// A `rewind` came while a durable turn is not over (it stopped part way,
/// or it waits for an event): a resume goes on with that turn, so nothing
/// is cut from under it. Taken again once the turn has ended (a turn of a
/// person's ends it).
pub const TURN_OPEN: &str = "turn_open";

/// The conversation has spent its budget, so no call was made (a
/// `side_question`); the error names the cap and how to raise it. Taken
/// again once a person raises the cap.
pub const OVER_BUDGET: &str = "over_budget";

/// A person's `turn` that no turn read, given back: the person stopped
/// (`interrupt`) the turn it was for, or the one it joined, before it was
/// read, or a second try also ended before reading it (a wait whose end
/// could not be written), so none of it runs. The session keeps no copy: its sender puts
/// the text back where it was typed (a front end, in front of what is
/// typed there now, in the order sent: [`GivenBack`](crate::GivenBack)).
/// Sent again, it runs. Another program's input is never given back so.
pub const UNREAD: &str = "unread";
