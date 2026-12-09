//! A client's prompt as one turn of the conversation: its content as the
//! human's text, a slash command the conversation answers run first, the
//! turn's end as the prompt's stop reason.

use std::sync::Arc;

use agent_client_protocol::{
    Error, ErrorCode, RequestCancellation,
    v1::schema::{ContentBlock, EmbeddedResourceResource, PromptResponse, StopReason as AcpStop},
};
use haest_core::error::report;
use haest_session::{Backend, Control, Input, SessionError};

use crate::{
    state::Live,
    translate::{stop_reason, turn_failed},
};

/// The prompt's blocks as the human's text: text as it is, a link to a
/// resource as its path (its URI when it is no file), and an embedded text
/// resource after the text, in a `<context>` block that names it.
///
/// # Errors
///
/// An image, audio or binary resource: haest-acp says it takes none of them.
pub(crate) fn text_of(blocks: &[ContentBlock]) -> Result<String, Error> {
    let mut text = String::new();
    let mut context = String::new();
    for block in blocks {
        match block {
            ContentBlock::Text(t) => text.push_str(&t.text),
            ContentBlock::ResourceLink(link) => {
                text.push_str(link.uri.strip_prefix("file://").unwrap_or(&link.uri));
            }
            ContentBlock::Resource(embedded) => match &embedded.resource {
                EmbeddedResourceResource::TextResourceContents(r) => {
                    context.push_str(&format!(
                        "\n\n<context ref=\"{}\">\n{}\n</context>",
                        r.uri, r.text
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
    let cancels = live.cancels();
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
    let outcome = match ended {
        Ok(outcome) => outcome,
        Err(e) => return not_run(e, cancelled.is_cancelled() || live.cancels() != cancels),
    };
    live.told().await;
    match stop_reason(outcome.stop_reason, outcome.limit.as_ref()) {
        Some(reason) => Ok(PromptResponse::new(reason)),
        None => Err(turn_failed(outcome)),
    }
}

/// The answer to a prompt the session did not run. One no turn read
/// ([`SessionError::Unread`]) after the client `cancelled` (this request,
/// or `session/cancel` while it ran) answers cancelled, as the spec has a
/// cancelled prompt answer; putting its text back in the editor's box is
/// the editor's to do. With no cancel (a second try also ended before it
/// read it: a wait whose end could not be written) it is an error, as any
/// other refusal is: the client never cancelled it.
fn not_run(e: SessionError, cancelled: bool) -> Result<PromptResponse, Error> {
    match e {
        SessionError::Unread if cancelled => Ok(PromptResponse::new(AcpStop::Cancelled)),
        e => Err(session_failed(e)),
    }
}

/// The session could not take the request.
pub(crate) fn session_failed(e: SessionError) -> Error {
    Error::new(ErrorCode::INTERNAL_ERROR, report(&e))
}

#[cfg(test)]
mod tests;
