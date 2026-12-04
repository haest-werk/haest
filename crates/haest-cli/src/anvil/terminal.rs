//! The questions asked at this terminal once a turn has ended, before the
//! REPL's prompt opens ([`ask`]): each block of the answer in turn, a line
//! at a time, through the terminal's own question as an approval is asked
//! (`ask.rs`: only what is typed once the question is drawn answers it).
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
use crate::{
    ask,
    render::{Asked, Kind},
    run::Session,
    term::TermUi,
};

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
/// ([`ask`]).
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
/// answer, unless another program's input waits or arrives meanwhile.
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
    // Input waiting already moved the conversation on.
    if now.queued == 0 {
        tokio::select! {
            stamps = answers(ui, &blocks) => {
                let Some(stamps) = stamps else {
                    return Ok(Then::Prompt);
                };
                stamps.iter().for_each(|s| questions.answered(s.block()));
                let xml: Vec<String> = stamps.iter().map(Stamp::to_xml).collect();
                return Ok(Then::Stamps(xml.join("\n")));
            }
            sent = moved_on(stream) => if !sent {
                return Ok(Then::Prompt);
            },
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
            let Some(line) = line(ui, &question.ask(), question.hidden()).await else {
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

/// The line the human types at `question`, drawn as the terminal's own
/// question, ended with Enter; `hidden`: not shown as it is typed. None on
/// Ctrl+D (keys typed before it included) or Ctrl+C, or when the question
/// can no longer be drawn (the conversation ended).
async fn line(ui: &TermUi, question: &str, hidden: bool) -> Option<String> {
    let _terminal = ui.stdin.lock().await;
    // The terminal's status says a question waits, never which.
    let asking = Asked {
        kind: Kind::Question,
        tool: None,
    };
    let mut answering = ui.ask(question, None, asking);
    if !answering.drawn().await {
        return None;
    }
    let read = async {
        if hidden {
            ask::read_hidden().await
        } else {
            ask::read_answer().await
        }
    };
    let line = tokio::select! {
        line = read => line,
        _ = tokio::signal::ctrl_c() => None,
    };
    answering.answered(line.as_deref());
    // Keys handed over with Ctrl+D never ended the line: they leave the
    // question as an empty Ctrl+D does, and answer nothing.
    line.filter(|l| l.ends_with('\n'))
}

/// Resolves once another program's input waits for a turn (true), or the
/// conversation's stream ends (false).
async fn moved_on(mut stream: Subscription) -> bool {
    while let Some(frame) = stream.recv().await {
        if let Body::Wire(Outbound::Status(now)) = &frame.body
            && now.queued > 0
        {
            return true;
        }
    }
    false
}
