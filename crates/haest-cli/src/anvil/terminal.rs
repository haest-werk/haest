//! The questions asked at this terminal once a turn has ended, before the
//! REPL's prompt opens ([`ask`](fn@ask)): each block of the answer in turn, a
//! line at a time, through the terminal's own question as an approval is
//! asked (`ask.rs`: only what is typed once the question is drawn answers
//! it).
//!
//! Ctrl+D or Ctrl+C leaves the questions: none is answered, and the prompt
//! opens for a reply in the human's own words, which goes as an ordinary
//! turn. Input another program sends meanwhile wins, as a peer's answer to
//! an approval does (D44): the questions are left, with no key pressed,
//! and its turn runs, or the gate holds it for the human's next message
//! ([`Then::MovedOn`]).

use anvil_md::Stamp;
use haest::{
    runtime::Ui,
    session::{Body, SessionError, Subscription},
    wire::Outbound,
};

use super::{
    Questions,
    open::DueBlock,
    question::{Question, Taken},
};
use crate::{ask, run::Session, term::TermUi};

/// The questions of `session` as it starts here: the kinds its `anvil`
/// setting asks, and the answer it ends with (a resumed one's) already
/// seen.
///
/// # Errors
///
/// [`SessionError::Closed`], when the conversation ended.
pub(crate) async fn questions(session: &Session) -> Result<Questions, SessionError> {
    session
        .with(|rt| {
            let kinds = rt.hooks().settings().anvil;
            let session = rt.session_id();
            Box::pin(async move { Questions::new(kinds, session, rt.agent().history()) })
        })
        .await
}

/// What the REPL does once the questions at this terminal are done
/// ([`ask`](fn@ask)).
pub(crate) enum Then {
    /// Nothing was asked, or the human left the questions: the prompt
    /// opens.
    Prompt,
    /// Input for a turn came in while they were asked (another program's):
    /// the questions stay unanswered, and it runs next, unless the gate on
    /// turns the human did not start holds it for the human's next message
    /// (the `max_agent_turns` cap).
    MovedOn,
    /// The stamps of the blocks answered, one per line in the order
    /// asked: the human's next turn.
    Stamps(String),
}

/// Asks the blocks `questions` says are due in the conversation's last
/// answer, unless input for a turn comes in meanwhile.
///
/// # Errors
///
/// [`SessionError::Closed`], when the conversation ended.
pub(crate) async fn ask(
    session: &Session,
    ui: &TermUi,
    questions: &mut Questions,
) -> Result<Then, SessionError> {
    if questions.asks_nothing() || ask::interactive(false).is_err() {
        return Ok(Then::Prompt);
    }
    let history = session.history().await?.messages;
    // Subscribed before the snapshot, so input that arrives between the
    // two is seen in the stream.
    let stream = session.subscribe(u64::MAX);
    let now = session.snapshot().await?;
    // What waits already (an arrival the gate holds for the human's next
    // message, which the answers then are) moves nothing on: only more.
    let waited = now.queued;
    let due = questions.due(&now.session, &history);
    if !due.answered.is_empty() {
        let ids = due.answered.join(", ");
        ui.info(&format!(
            "Already answered in this conversation, so not asked again: {ids}."
        ));
    }
    let blocks = due.blocks;
    if blocks.is_empty() {
        return Ok(Then::Prompt);
    }
    tokio::select! {
        stamps = answers(ui, &blocks) => {
            let Some(stamps) = stamps else {
                return Ok(Then::Prompt);
            };
            stamps.iter().for_each(|s| questions.answered(s.block()));
            let xml: Vec<String> = stamps.iter().map(Stamp::to_xml).collect();
            return Ok(Then::Stamps(xml.join("\n")));
        }
        sent = moved_on(stream, waited) => if !sent {
            return Ok(Then::Prompt);
        },
    }
    ui.info(
        "Input for haest came in, so the questions stay unanswered: it runs next, or goes with your next message if haest holds it.",
    );
    Ok(Then::MovedOn)
}

/// The human's answers to `blocks`, in order; None once they leave.
async fn answers(ui: &TermUi, blocks: &[DueBlock]) -> Option<Vec<Stamp>> {
    let drawn = ui.term.lock().unwrap().draws_markdown();
    let what = match blocks.len() {
        1 => "a question: answer it".to_owned(),
        n => format!("{n} questions: answer each"),
    };
    ui.info(&format!(
        "The answer asks {what} below, or press Ctrl+D to leave and reply in your own words."
    ));
    let mut stamps = Vec::new();
    for due in blocks {
        // Its rows are numbered on the screen only in a frame.
        let mut question = Question::new(&due.block, drawn && due.framed);
        loop {
            let Some(line) = ui.line(&question.ask(), question.hidden(), |_| {}).await else {
                ui.info("Left the questions unanswered: reply at the prompt.");
                return None;
            };
            match question.take(&line) {
                Taken::Next => {}
                Taken::Refused(why) => ui.warn(&why),
                Taken::Stamped(stamp, said) => {
                    ui.info(&said);
                    stamps.push(stamp);
                    break;
                }
            }
        }
    }
    Some(stamps)
}

/// Resolves once more input waits for a turn than the `waited` there was as
/// the questions began (true), or the conversation's stream ends (false).
/// The stream is followed from before that count was taken: input that came
/// in between is in the count, and counts as waiting already.
async fn moved_on(mut stream: Subscription, waited: usize) -> bool {
    while let Some(frame) = stream.recv().await {
        if let Body::Wire(Outbound::Status(now)) = &frame.body
            && now.queued > waited
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use haest::{
        session::Hub,
        wire::{Path, State},
    };

    use super::*;
    use crate::render::tests::status_of;

    /// A status that says `queued` wait.
    fn waits(queued: usize) -> Outbound {
        let mut status = status_of(State::Idle, "m");
        status.queued = queued;
        Outbound::Status(status)
    }

    /// What waited as the questions began (an arrival the gate holds for
    /// the human's next message) moves nothing on, however often a status
    /// says it again; one more input does.
    #[tokio::test]
    async fn only_input_beyond_what_waited_moves_the_questions_on() {
        let hub = Hub::new("s");
        let stream = hub.subscribe(u64::MAX);
        hub.publish(Path::main(), waits(1));
        hub.publish(Path::main(), waits(1));
        hub.close();
        assert!(!moved_on(stream, 1).await, "what waited already");

        let hub = Hub::new("s");
        let stream = hub.subscribe(u64::MAX);
        hub.publish(Path::main(), waits(1));
        hub.publish(Path::main(), waits(2));
        assert!(moved_on(stream, 1).await, "one more");
    }
}
