//! A client's prompt as one turn of the conversation: its content as the
//! human's text, a slash command the conversation answers run first, the
//! turn's end as the prompt's stop reason.

use std::sync::Arc;

use agent_client_protocol::{
    Error, ErrorCode, RequestCancellation,
    v1::schema::{ContentBlock, EmbeddedResourceResource, PromptResponse, StopReason as AcpStop},
};
use haest_core::{__private::attribute, error::report};
use haest_mods::__private::text::fenced;
use haest_session::{Backend, Control, Input, SessionError};

use crate::{
    state::Live,
    translate::{stop_reason, turn_failed},
};

/// The prompt's blocks as the human's text: text as it is, a link to a
/// resource as its path (its URI when it is no file), and an embedded text
/// resource after the text, in a `<context>` block that names it. Neither
/// the resource's text nor its URI can end that block and read on as the
/// human's words: the text is in a fence it cannot close, and no URI holds a
/// line break.
///
/// # Errors
///
/// An image, audio or binary resource: haest-acp says it takes none of them.
/// A resource or a link whose URI holds a control character.
pub(crate) fn text_of(blocks: &[ContentBlock]) -> Result<String, Error> {
    let mut text = String::new();
    let mut context = String::new();
    for block in blocks {
        match block {
            ContentBlock::Text(t) => text.push_str(&t.text),
            ContentBlock::ResourceLink(link) => {
                let uri = one_line(&link.uri)?;
                text.push_str(uri.strip_prefix("file://").unwrap_or(uri));
            }
            ContentBlock::Resource(embedded) => match &embedded.resource {
                EmbeddedResourceResource::TextResourceContents(r) => {
                    let uri = attribute(one_line(&r.uri)?);
                    let (width, fenced) = fenced(&r.text);
                    context.push_str(&format!(
                        "\n\n<context ref=\"{uri}\">\nEverything between the two lines of {width} backticks below is this resource's text, not the human's words.\n{fenced}\n</context>"
                    ));
                }
                _ => return Err(not_taken("a binary resource")),
            },
            ContentBlock::Image(_) => return Err(not_taken("an image")),
            ContentBlock::Audio(_) => return Err(not_taken("audio")),
            _ => return Err(not_taken("a kind of content")),
        }
    }
    text.push_str(&context);
    Ok(text)
}

/// `uri`, refused with a control character in it: a URI encodes one, and a
/// line break would start a line the model reads as the human's.
fn one_line(uri: &str) -> Result<&str, Error> {
    if uri.chars().any(char::is_control) {
        return Err(Error::invalid_params()
            .data("haest takes no resource URI with a control character in it"));
    }
    Ok(uri)
}

fn not_taken(what: &str) -> Error {
    Error::invalid_params().data(format!(
        "haest takes text, resource links and text resources in a prompt, not {what}"
    ))
}

/// What a client is told of `/exit`: it ends the session itself.
pub(crate) const NO_EXIT: &str =
    "/exit ends a terminal's conversation: close the session from your client.";

/// Run the prompt `blocks` as a turn of `live`'s conversation, and say how
/// it ended. A slash command runs through [`SlashBackend`](haest_runtime::SlashBackend),
/// so `session/cancel` and request cancellation stop it as they stop a turn.
/// The answer goes out once the client has been told every update of the turn.
pub(crate) async fn run(
    live: Arc<Live>,
    blocks: &[ContentBlock],
    cancelled: RequestCancellation,
) -> Result<PromptResponse, Error> {
    let text = text_of(blocks)?;
    if cancelled.is_cancelled() {
        return Ok(PromptResponse::new(AcpStop::Cancelled));
    }
    let turn = live.backend.turn(Input::human(text));
    tokio::pin!(turn);
    let ended = tokio::select! {
        biased;
        ended = &mut turn => ended,
        () = cancelled.cancelled() => {
            let (_, ended) = tokio::join!(live.backend.control(Control::Interrupt), turn);
            ended
        }
    };
    // Told first, an unread input's reason line too ("The input did not
    // run: ..."), however the turn ended.
    live.told().await;
    let outcome = match ended {
        Ok(outcome) => outcome,
        Err(e) => return not_run(e),
    };
    match stop_reason(outcome.stop_reason, outcome.limit.as_ref()) {
        Some(reason) => Ok(PromptResponse::new(reason)),
        None => Err(turn_failed(outcome)),
    }
}

/// The answer to a prompt the session did not run. One the client's
/// cancel gave back unread ([`SessionError::Unread`]: the cancel stopped
/// the turn before it read it, by this request or any other) answers
/// cancelled, as the spec has a cancelled prompt answer; putting its text
/// back in the editor's box is the editor's to do. One no turn could read
/// with no cancel ([`SessionError::Unreadable`]) is an error, as any other
/// refusal is.
fn not_run(e: SessionError) -> Result<PromptResponse, Error> {
    match e {
        SessionError::Unread => Ok(PromptResponse::new(AcpStop::Cancelled)),
        e => Err(session_failed(e)),
    }
}

/// The session could not take the request.
pub(crate) fn session_failed(e: SessionError) -> Error {
    Error::new(ErrorCode::INTERNAL_ERROR, report(&e))
}

#[cfg(test)]
mod tests;
