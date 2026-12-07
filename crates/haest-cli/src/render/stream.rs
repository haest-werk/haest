//! The session's stream, frame by frame: in json mode each frame's line as it
//! is, otherwise what the human reads of it.

use std::{io::Write, time::Instant};

use haest::{
    LoopEvent,
    mods::{
        __private::shown::{ALLOWED, About},
        ApprovalRequest,
    },
    session::{Body, Frame},
    wire::{Answer, Answerer, Outbound, State, encode_line},
};

use super::{Level, Renderer, Tone, counted, first_line};
use crate::{markdown::kept_rows, mods::about};

impl<O: Write, E: Write> Renderer<O, E> {
    /// One frame of the session's stream: in json mode its line as it is;
    /// otherwise what the human reads of it. The line that ends a turn of
    /// the conversation's own comes once the session is idle, with the
    /// session's total from that status. `now`: when it came.
    pub(crate) fn frame(&mut self, frame: &Frame, now: Instant) {
        self.after_lost_question(frame.seq);
        self.turn_frame(frame);
        if self.json {
            return self.json_frame(frame);
        }
        let ran = self.status.phase().is_some();
        self.status.on_frame(frame, now);
        let subagent = frame.path.segments().nth(1);
        match (&frame.body, subagent) {
            (Body::Loop(ev), None) => {
                if let LoopEvent::TurnEnd {
                    usage, duration_ms, ..
                } = ev
                {
                    let (usage, duration_ms) = (usage.clone(), *duration_ms);
                    self.last_turn = Some(super::cost::Ended { usage, duration_ms });
                }
                self.turn_event(ev);
            }
            (Body::Loop(ev), Some(id)) => {
                if let Some((level, text)) = self.agents.loop_event(id, ev) {
                    self.notice(level, &text);
                }
            }
            (Body::Wire(wire), subagent) => self.wire(frame.seq, wire, subagent, ran),
        }
        // The open line prompt stays the row under what the frame drew.
        if self.above.is_some() {
            self.under_the_prompt();
        }
        // The pane's status rows follow the frame, with the turn as this
        // renderer sees it now (one `TurnStatus` for both); kept while no
        // pane is up, so one that comes up has them.
        if self.pane_rows.on(frame, &self.status)
            && let Some(pane) = &self.pane
        {
            pane.status(&self.pane_rows);
        }
    }

    /// `frame`'s line on stdout, as the stream has it (json mode).
    pub(super) fn json_frame(&mut self, frame: &Frame) {
        let _ = self.out.write_all(encode_line(frame).as_bytes());
        let _ = self.out.flush();
        self.wrote(frame.seq);
    }

    /// One of the wire's own frames, frame `seq` of the stream, in text mode.
    /// `ran`: something ran before it (a turn, the human's /compact).
    fn wire(&mut self, seq: u64, frame: &Outbound, subagent: Option<&str>, ran: bool) {
        match (frame, subagent) {
            (Outbound::Notice { level, text }, _) => self.notice(*level, text),
            // A watcher read the approval ask's line: the terminal's
            // question on the same ask says it again.
            (Outbound::Ask(q), _) if self.watching && q.approval.is_some() => {}
            (Outbound::Ask(q), _) => self.asked(seq, &q.text, q.kind),
            (Outbound::Status(status), None) => {
                // More input sent than the last status said while the
                // prompt holds the session: another program's (the human's
                // own line waits for the prompt to close). An arrival is in
                // `queued` alone, and says so with its own line.
                if status.inputs > self.inputs && self.arrival_waits() {
                    self.notice(
                        Level::Info,
                        "Input from another program waits: haest runs it when you press Enter.",
                    );
                }
                // At the line prompt nothing lists what waits (the pane
                // has rows for it): a peer's text that newly waits while
                // a turn (or a /compact) runs is said once, dim, as its
                // own line. Between turns nothing is said, and a watcher
                // (`attach`) never announces: a text a stop gives back
                // unread was never shown there.
                if self.pane.is_none() && !self.watching && status.state != State::Idle {
                    let mut seen = self.waiting.clone();
                    for text in &status.waiting {
                        if let Some(at) = seen.iter().position(|t| t == text) {
                            seen.remove(at);
                        } else {
                            self.note(Tone::Dim, &format!("queued: {}", first_line(text)));
                        }
                    }
                }
                self.waiting.clone_from(&status.waiting);
                self.inputs = status.inputs;
                self.on_state(ran);
                if status.state == State::Idle
                    && let Some(ended) = self.last_turn.take()
                {
                    self.turn_ended(&ended, super::SessionSpend::of(status));
                }
            }
            // A watcher's view of an ask another peer answers, its text
            // as the conversation's own terminal shows it. There the ask
            // is its own question, drawn as one, and given up with it.
            // Each line about an ask fits this terminal as it is now.
            (Outbound::ApprovalAsk(a), _) if self.watching => {
                let req = asked(&a.tool_name, &a.description, &a.preview);
                let tail = format!(" (ask {})", a.ask);
                let line = About {
                    lead: "Approval asked for ",
                    mid: ": ",
                    tail: &tail,
                };
                let line = self.about_here(&req, &line);
                self.notice(Level::Warning, &line);
            }
            (Outbound::ApprovalWithdrawn { ask }, _) if self.watching => {
                self.note(Tone::Dim, &format!("(approval ask {ask} withdrawn)"));
            }
            (Outbound::ApprovalAnswered { ask, answer, by }, _) => {
                self.approval_answered(*ask, *answer, *by);
            }
            (Outbound::ApprovalAuto(a), _) => {
                let req = asked(&a.tool_name, &a.description, &a.preview);
                let line = self.about_here(&req, &ALLOWED);
                self.notice(Level::Info, &line);
            }
            (Outbound::SubagentStarted(s), Some(id)) => {
                // One row of this terminal; a json line has no rows.
                let width = if self.json {
                    usize::MAX
                } else {
                    (self.columns)()
                };
                let (level, text) =
                    (self.agents).started(id, &s.name, &s.parent, &s.description, width);
                self.notice(level, &text);
            }
            (Outbound::SubagentStopped { ok }, Some(id)) => {
                let (level, text) = self.agents.stopped(id, *ok);
                self.notice(level, &text);
            }
            (Outbound::Gap { missed, .. }, _) => {
                let events = missed.map_or("Some events".to_string(), |n| counted(n, "event"));
                self.note(
                    Tone::Dim,
                    &format!("({events} not shown: the terminal fell behind)"),
                );
            }
            _ => {}
        }
    }

    /// The conversation's own status came, and what runs follows it (the
    /// human's /compact is the spinner's phase while it runs,
    /// [`TurnStatus::on_frame`](super::TurnStatus::on_frame)); `ran`:
    /// something ran before it. The terminal is told it works once a
    /// compaction starts, and that it is idle again once it ended.
    fn on_state(&mut self, ran: bool) {
        match (ran, self.status.phase().is_some()) {
            (false, true) => self.report_phase(),
            (true, false) => self.report(super::program_status::Status::Idle),
            _ => {}
        }
    }

    /// Approval ask `ask` was answered `answer` by `by` (None: an answer a
    /// newer haest added, which may let the call run, so said as no more
    /// than an answer). A watcher reads who answered; at the conversation's
    /// own terminal only a peer's answer is news (the human typed their
    /// own): it is why the question above ended.
    fn approval_answered(&mut self, ask: u64, answer: Option<Answer>, by: Answerer) {
        if self.watching {
            let who = match by {
                Answerer::Terminal => "at its terminal",
                _ => "by another program",
            };
            let answer = answer.map(|a| format!(": {a}")).unwrap_or_default();
            let line = format!("(approval ask {ask} answered {who}{answer})");
            return self.note(Tone::Dim, &line);
        }
        if by == Answerer::Terminal {
            return;
        }
        let text = match answer {
            Some(Answer::Allow) => "Another program allowed it.",
            Some(Answer::Always) => "Another program allowed it, and the same from now on.",
            Some(Answer::Deny) => "Another program denied it.",
            _ => "Another program answered it.",
        };
        self.notice(Level::Info, text);
    }

    /// `line` about `req`, laid out here for this terminal as it is now
    /// ([`about`]), in the rows the TUI's pane draws it in ([`kept_rows`]):
    /// haest's words wider than the terminal break at a space, never inside
    /// a word. A line the asking process lays out goes into the stream as
    /// a notice, for its own terminal, and is drawn as it came.
    fn about_here(&self, req: &ApprovalRequest, line: &About<'_>) -> String {
        let cols = (self.columns)();
        kept_rows(&about(req, line, cols), cols).join("\n")
    }
}

/// The ask a frame about one tells of: `tool_name`'s, saying `description`,
/// its input shown as `preview`, as the lines about an ask draw it
/// ([`about`]).
fn asked(tool_name: &str, description: &str, preview: &str) -> ApprovalRequest {
    ApprovalRequest::new(tool_name, description).with_input_preview(preview)
}

#[cfg(test)]
mod tests;
