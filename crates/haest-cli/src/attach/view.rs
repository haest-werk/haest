//! What an attached terminal knows of the session as its stream goes by:
//! the approval asks open (each answered on the prompt's next line, oldest
//! first), whether a turn runs (Ctrl+C stops it), and which answers were
//! typed here. Also what a typed line means.

use std::collections::{HashSet, VecDeque};

use haest::{
    mods::ApprovalRequest,
    session::{Body, Frame},
    wire::{Answer, Level, Outbound, State},
};

use crate::mods::asked;

/// How an approval ask is answered here.
const ANSWER_HERE: &str = "Answer at the prompt: y (yes), a (always) or n (no).";

/// One line typed at the attached prompt.
#[derive(Debug, PartialEq)]
pub(super) enum Line {
    /// Leave the session running: `/detach` (and the words that quit a
    /// terminal, `/exit`, `/quit`).
    Detach,
    /// End the session: `/stop`.
    Stop,
    /// What this prompt takes, then the session's own commands.
    Help,
    /// The answer to the oldest approval ask open.
    Answer { ask: u64, answer: Answer },
    /// Input for the conversation, a slash command too (the session
    /// resolves it).
    Send(String),
}

/// What the terminal shows of one frame.
#[derive(Debug, PartialEq)]
pub(super) enum Shown {
    /// The frame, as any watcher shows it.
    Frame,
    /// This line instead.
    Line(Level, String),
    /// Nothing.
    Nothing,
}

#[derive(Debug, Default)]
pub(super) struct View {
    /// The approval asks open, oldest first.
    asks: VecDeque<u64>,
    /// The asks answered here, until their answer is in the stream.
    mine: HashSet<u64>,
    /// A turn of the conversation's own runs.
    running: bool,
}

impl View {
    /// A turn of the conversation's own runs, as the last status said.
    pub(super) fn running(&self) -> bool {
        self.running
    }

    /// What `typed` means here. y / yes, a / always, n / no answer the
    /// oldest approval ask open, while one is; any other line is input.
    pub(super) fn line(&mut self, typed: &str) -> Line {
        let line = typed.trim();
        match line {
            "/detach" | "/exit" | "/quit" => return Line::Detach,
            "/stop" => return Line::Stop,
            "/help" => return Line::Help,
            _ => {}
        }
        if let Some(&ask) = self.asks.front()
            && let Some(answer) = answer_of(line)
        {
            self.mine.insert(ask);
            return Line::Answer { ask, answer };
        }
        Line::Send(typed.to_string())
    }

    /// `frame` taken in, and what to show of it: an approval ask is a
    /// question answered here, its end a line unless it was answered here;
    /// a connection's own frames are nothing.
    pub(super) fn frame(&mut self, frame: &Frame) -> Shown {
        let Body::Wire(wire) = &frame.body else {
            return Shown::Frame;
        };
        match wire {
            Outbound::Hello { .. } | Outbound::Reply { .. } => Shown::Nothing,
            Outbound::Status(now) if frame.path.is_main() => {
                self.running = now.state == State::Running;
                Shown::Frame
            }
            Outbound::ApprovalAsk {
                ask,
                tool_name,
                description,
                preview,
                ..
            } => {
                self.asks.push_back(*ask);
                let req = ApprovalRequest::new(tool_name.clone(), description.clone())
                    .with_input_preview(preview.clone());
                Shown::Line(Level::Warning, format!("{}\n{ANSWER_HERE}", asked(&req)))
            }
            Outbound::ApprovalAnswered { ask, answer, .. } => {
                self.asks.retain(|a| a != ask);
                if self.mine.remove(ask) {
                    return Shown::Nothing;
                }
                let text = match answer {
                    Answer::Allow => "Allowed elsewhere.",
                    Answer::Always => "Allowed elsewhere, and the same from now on.",
                    _ => "Denied elsewhere.",
                };
                Shown::Line(Level::Info, text.into())
            }
            Outbound::ApprovalWithdrawn { ask } => {
                let open = self.asks.contains(ask);
                self.asks.retain(|a| a != ask);
                self.mine.remove(ask);
                if open {
                    Shown::Line(Level::Info, "(nobody needs that answer now)".into())
                } else {
                    Shown::Nothing
                }
            }
            // A terminal's own question on an approval ask: asked above.
            Outbound::Ask {
                approval: Some(_), ..
            } => Shown::Nothing,
            _ => Shown::Frame,
        }
    }
}

/// An answer to an approval ask, if `line` is one.
fn answer_of(line: &str) -> Option<Answer> {
    match line.to_ascii_lowercase().as_str() {
        "y" | "yes" => Some(Answer::Allow),
        "a" | "always" => Some(Answer::Always),
        "n" | "no" => Some(Answer::Deny),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use haest::wire::{Answerer, Snapshot};

    use super::*;
    use crate::render::tests::wire_frame;

    fn approval_ask(ask: u64) -> Frame {
        wire_frame(
            ask,
            Outbound::ApprovalAsk {
                ask,
                tool_name: "Bash".into(),
                tool_call_id: None,
                description: "delete the build dir".into(),
                preview: "rm -rf build".into(),
                key: None,
            },
        )
    }

    fn answered(seq: u64, ask: u64, answer: Answer) -> Frame {
        let by = Answerer::Peer;
        wire_frame(seq, Outbound::ApprovalAnswered { ask, answer, by })
    }

    /// While an ask is open, y / a / n answer the oldest one; with none
    /// open, or any other line, it is input.
    #[test]
    fn a_yes_answers_the_oldest_ask_open_and_is_input_when_none_is() {
        let mut view = View::default();
        assert_eq!(view.line("y"), Line::Send("y".into()));
        let Shown::Line(Level::Warning, question) = view.frame(&approval_ask(3)) else {
            panic!("an ask is a question");
        };
        assert!(question.contains("rm -rf build") && question.contains("y (yes)"));
        view.frame(&approval_ask(4));
        assert_eq!(view.line("fix it"), Line::Send("fix it".into()));
        let allow = Answer::Allow;
        assert_eq!(
            view.line(" Y "),
            Line::Answer {
                ask: 3,
                answer: allow
            }
        );
        // Its answer in the stream: typed here, so no line.
        assert_eq!(view.frame(&answered(5, 3, allow)), Shown::Nothing);
        let always = Answer::Always;
        assert_eq!(
            view.line("always"),
            Line::Answer {
                ask: 4,
                answer: always
            }
        );
    }

    /// An ask answered elsewhere, or withdrawn, says so and is no longer
    /// open.
    #[test]
    fn an_ask_answered_elsewhere_or_withdrawn_says_so_and_closes() {
        let mut view = View::default();
        view.frame(&approval_ask(3));
        let Shown::Line(_, said) = view.frame(&answered(4, 3, Answer::Deny)) else {
            panic!("an answer from elsewhere is a line");
        };
        assert!(said.contains("Denied"), "{said}");
        assert_eq!(view.line("n"), Line::Send("n".into()));

        view.frame(&approval_ask(5));
        let withdrawn = wire_frame(6, Outbound::ApprovalWithdrawn { ask: 5 });
        assert!(matches!(view.frame(&withdrawn), Shown::Line(..)));
        assert_eq!(view.line("y"), Line::Send("y".into()));
        // One that was never open here is no news.
        assert_eq!(view.frame(&withdrawn), Shown::Nothing);
    }

    #[test]
    fn the_prompts_own_words_leave_stop_or_help() {
        let mut view = View::default();
        for leave in ["/detach", "/exit", " /quit "] {
            assert_eq!(view.line(leave), Line::Detach);
        }
        assert_eq!(view.line("/stop"), Line::Stop);
        assert_eq!(view.line("/help"), Line::Help);
        assert_eq!(view.line("/compact"), Line::Send("/compact".into()));
    }

    #[test]
    fn a_status_says_whether_a_turn_runs() {
        let status = |seq, state| {
            wire_frame(
                seq,
                Outbound::Status(Snapshot {
                    state,
                    session: "s".into(),
                    model_spec: "m".into(),
                    effort: None,
                    usd: None,
                    queued: 0,
                    messages: 0,
                    last_seq: 0,
                }),
            )
        };
        let mut view = View::default();
        assert_eq!(view.frame(&status(1, State::Running)), Shown::Frame);
        assert!(view.running());
        view.frame(&status(2, State::Idle));
        assert!(!view.running());
    }
}
