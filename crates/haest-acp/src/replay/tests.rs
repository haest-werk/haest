//! A loaded history told as it went by: the loop's own nudge as the notice
//! the live turn told, a quiet nudge only with a reply that showed (T142),
//! and the reply it kept from the human not at all.

use std::path::Path;

use haest_core::{
    AssistantMessage, AssistantPart, Message, ToolSourceRef, Tools, UserMessage, messages::Nudge,
};
use haest_wire::Level;

use super::replay;
use crate::{state::ClientCaps, testing::telling};

const NUDGE: &str = "Act, or reply with nothing.";

#[tokio::test]
async fn a_quiet_nudge_and_its_hidden_reply_are_not_told_at_all() {
    let mut shown = AssistantMessage::start("p", "m");
    shown.content.push(AssistantPart::text("Here it is."));
    let mut kept = AssistantMessage::start("p", "m");
    kept.content.push(AssistantPart::text("<!-- empty -->"));
    kept.hidden = true;
    // The loop's quiet nudge, as the session file holds it.
    let mut nudge = UserMessage::new(NUDGE);
    nudge.nudge = Some(Nudge::Quiet);
    let history = [
        Message::Assistant(shown.clone()),
        Message::User(nudge),
        Message::Assistant(kept),
    ];
    let tools = ToolSourceRef::new(Tools::new());
    let told = telling(ClientCaps::default(), async |tell| {
        replay(tell, &history, &[], &tools, Path::new("/w"));
    })
    .await;
    let live = telling(ClientCaps::default(), async |tell| {
        replay(
            tell,
            &[Message::Assistant(shown)],
            &[],
            &tools,
            Path::new("/w"),
        );
    })
    .await;
    assert_eq!(told, live);
}

/// A quiet nudge whose reply acted is told as its notice, then the reply,
/// as the live turn told them.
#[tokio::test]
async fn a_quiet_nudge_whose_reply_showed_is_told_as_its_notice() {
    let mut acts = AssistantMessage::start("p", "m");
    acts.content.push(AssistantPart::text("Running them."));
    let mut nudge = UserMessage::new(NUDGE);
    nudge.nudge = Some(Nudge::Quiet);
    let history = [Message::User(nudge), Message::Assistant(acts.clone())];
    let tools = ToolSourceRef::new(Tools::new());
    let told = telling(ClientCaps::default(), async |tell| {
        replay(tell, &history, &[], &tools, Path::new("/w"));
    })
    .await;
    let live = telling(ClientCaps::default(), async |tell| {
        tell.notice(Level::Warning, NUDGE);
        replay(
            tell,
            &[Message::Assistant(acts)],
            &[],
            &tools,
            Path::new("/w"),
        );
    })
    .await;
    assert_eq!(told, live);
}
