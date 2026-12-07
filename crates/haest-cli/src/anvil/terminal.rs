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
    wire::{Outbound, Snapshot},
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
    /// Another program's input waits for a turn: the questions stay
    /// unanswered, and it runs next, unless the gate on turns the human did
    /// not start holds it for the human's next message (the
    /// `max_agent_turns` cap).
    MovedOn,
    /// The stamps of the blocks answered, one per line in the order
    /// asked: the human's next turn.
    Stamps(String),
}

/// Asks the blocks `questions` says are due in the conversation's last
/// answer, unless another program's input waits or comes in meanwhile.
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
        // Input waiting already moved the conversation on: nothing is
        // asked (the questions are polled only after that is looked at).
        biased;
        sent = moved_on(&now, stream) => if !sent {
            return Ok(Then::Prompt);
        },
        stamps = answers(ui, &blocks) => {
            let Some(stamps) = stamps else {
                return Ok(Then::Prompt);
            };
            stamps.iter().for_each(|s| questions.answered(s.block()));
            let xml: Vec<String> = stamps.iter().map(Stamp::to_xml).collect();
            return Ok(Then::Stamps(xml.join("\n")));
        }
    }
    ui.info(
        "Another program sent input, so the questions stay unanswered: it runs next, or goes with your next message if haest holds it.",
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

/// Resolves once another program's input waits for a turn (true): in the
/// snapshot `now` the questions began with, at once, or in a status the
/// `stream` says after it; false once the stream ends. Read from
/// `Snapshot::inputs`, which the session counts in the same read as
/// `queued`: an arrival (a job's or a subagent's end, one the gate holds for
/// the human's next message) is in `queued` alone, and waits for the prompt
/// (PLAN D93). Under the terminal's hold no line of its own human is sent,
/// so input is another program's. The stream is followed from before `now`
/// was taken, so input sent between the hold and the snapshot is in one of
/// the two.
async fn moved_on(now: &Snapshot, mut stream: Subscription) -> bool {
    if now.inputs > 0 {
        return true;
    }
    while let Some(frame) = stream.recv().await {
        if let Body::Wire(Outbound::Status(then)) = &frame.body
            && then.inputs > 0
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

    /// A status that says `queued` wait, `inputs` of them sent for a turn.
    fn waits(queued: usize, inputs: usize) -> Snapshot {
        let mut status = status_of(State::Idle, "m");
        status.queued = queued;
        status.inputs = inputs;
        status
    }

    /// Whether the questions begun at snapshot `now` move on, the stream
    /// after it saying `then` and ending.
    async fn moves_on(now: Snapshot, then: &[Snapshot]) -> bool {
        let hub = Hub::new("s");
        let stream = hub.subscribe(u64::MAX);
        for status in then {
            hub.publish(Path::main(), Outbound::Status(status.clone()));
        }
        hub.close();
        moved_on(&now, stream).await
    }

    /// Another program's input that waits as the questions begin (sent
    /// between the hold and the snapshot) moves them on at once; an
    /// arrival the gate holds for the human's next message, which the
    /// answers then are, does not, however often a status says it again.
    #[tokio::test]
    async fn input_waiting_as_they_begin_moves_them_on_a_held_arrival_does_not() {
        assert!(moves_on(waits(1, 1), &[]).await, "input sent before");
        let held = waits(1, 0);
        assert!(!moves_on(held.clone(), &[held]).await, "a held arrival");
    }

    /// While they are asked, another program's input moves them on; an
    /// arrival (a job's end, counted in `queued` by the next status) waits
    /// for the prompt, as D93 has it.
    #[tokio::test]
    async fn input_sent_while_they_are_asked_moves_them_on_an_arrival_does_not() {
        let idle = waits(0, 0);
        assert!(!moves_on(idle.clone(), &[waits(1, 0)]).await, "an arrival");
        let sent = [waits(1, 0), waits(2, 1)];
        assert!(moves_on(idle, &sent).await, "input sent");
    }
}
