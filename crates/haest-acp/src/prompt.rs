//! A client's prompt as one turn of the conversation: its content as the
//! human's text, a slash command the conversation answers run first, the
//! turn's end as the prompt's stop reason.

use std::sync::Arc;

use agent_client_protocol::{
    Error, ErrorCode, RequestCancellation,
    v1::schema::{ContentBlock, EmbeddedResourceResource, PromptResponse, StopReason as AcpStop},
};
use haest_core::error::report;
use haest_runtime::Slash;
use haest_session::{Control, Input, SessionError};
use tokio_util::sync::CancellationToken;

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
const NO_EXIT: &str = "/exit ends a terminal's conversation: close the session from your client.";

/// What a line comes to: text for the model, or nothing (a command did its
/// work). haest's own commands, the mods' and the skills' run as on every
/// host ([`Runtime::slash`](haest_runtime::Runtime::slash)).
async fn resolve(live: &Live, text: String) -> Result<Option<String>, Error> {
    // Plain text never waits for the conversation: it may steer a turn.
    if !text.trim().starts_with('/') {
        return Ok(Some(text));
    }
    let cancel = CancellationToken::new();
    let outcome = live
        .session
        .with(move |rt| {
            Box::pin(async move {
                let outcome = rt.slash(&text, &cancel).await;
                if outcome == Slash::Exit {
                    rt.hooks().info(NO_EXIT);
                }
                outcome
            })
        })
        .await
        .map_err(session_failed)?;
    Ok(match outcome {
        Slash::Send(text) => Some(text),
        // Done, Exit, or an outcome newer than this crate: the command had
        // its say.
        _ => None,
    })
}

/// Run the prompt `blocks` as a turn of `live`'s conversation, and say how
/// it ended. The client cancelling the request stops the turn, as
/// `session/cancel` does. The answer goes out once the client has been told
/// every update of the turn.
pub(crate) async fn run(
    live: Arc<Live>,
    blocks: &[ContentBlock],
    cancelled: RequestCancellation,
) -> Result<PromptResponse, Error> {
    let text = text_of(blocks)?;
    let Some(text) = resolve(&live, text).await? else {
        live.told().await;
        return Ok(PromptResponse::new(AcpStop::EndTurn));
    };
    let turn = live
        .session
        .send_input(Input::human(text))
        .map_err(session_failed)?;
    tokio::pin!(turn);
    let ended = tokio::select! {
        ended = &mut turn => ended,
        () = cancelled.cancelled() => {
            let _ = live.session.control(Control::Interrupt).await;
            turn.await
        }
    };
    let outcome = match ended {
        Ok(outcome) => outcome,
        Err(e) => return not_run(e),
    };
    live.told().await;
    match stop_reason(outcome.stop_reason, outcome.limit.as_ref()) {
        Some(reason) => Ok(PromptResponse::new(reason)),
        None => Err(turn_failed(outcome)),
    }
}

/// The answer to a prompt the session did not run: one the person's stop
/// gave back unread ([`SessionError::Unread`]: it was sent while a turn
/// ran, and the cancel came first) answers cancelled, as the spec has a
/// cancelled prompt answer. Putting its text back in the editor's box is
/// the editor's to do. Any other refusal is an error.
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
mod tests {
    use agent_client_protocol::v1::schema::{
        EmbeddedResource, ImageContent, ResourceLink, TextContent, TextResourceContents,
    };

    use super::*;

    /// A prompt the person's stop gave back unread answers cancelled, as
    /// the spec has a cancelled prompt answer; the session closing is
    /// still an error.
    #[test]
    fn a_prompt_given_back_unread_answers_cancelled() {
        let unread = not_run(SessionError::Unread).map(|r| r.stop_reason);
        assert_eq!(unread.ok(), Some(AcpStop::Cancelled));
        let closed = not_run(SessionError::Closed).map(|r| r.stop_reason);
        assert_eq!(
            closed.err().map(|e| e.code),
            Some(ErrorCode::INTERNAL_ERROR)
        );
    }

    #[test]
    fn a_prompt_is_its_text_its_links_paths_and_its_resources_after() {
        let blocks = vec![
            ContentBlock::Text(TextContent::new("look at ")),
            ContentBlock::ResourceLink(ResourceLink::new("a.rs", "file:///w/a.rs")),
            ContentBlock::Text(TextContent::new(" please")),
            ContentBlock::Resource(EmbeddedResource::new(
                EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                    "fn main() {}",
                    "file:///w/b.rs",
                )),
            )),
        ];
        let text = text_of(&blocks).unwrap();
        let (said, context) = text.split_once("\n\n").unwrap();
        assert_eq!(said, "look at /w/a.rs please");
        assert!(context.contains("file:///w/b.rs") && context.contains("fn main() {}"));
    }

    /// haest never says it takes images: one is refused, never dropped.
    #[test]
    fn an_image_is_refused_not_dropped() {
        let blocks = vec![
            ContentBlock::Text(TextContent::new("what is this")),
            ContentBlock::Image(ImageContent::new("aGk=", "image/png")),
        ];
        assert!(text_of(&blocks).is_err());
    }
}
