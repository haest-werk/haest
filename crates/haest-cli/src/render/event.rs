//! One event of the conversation's own turn, as it reaches the terminal:
//! its line in json mode; otherwise the answer, a tool's block, a thought,
//! a guard's warning or the turn's failure, and the spinner and the
//! terminal's status told what the turn does.

use std::io::Write;

use haest::{AssistantMessage, LoopEvent, StopReason, core::remedy::Limit};

use super::{PROMPT, Renderer, Tone, program_status::Status};
use crate::anvil;

impl<O: Write, E: Write> Renderer<O, E> {
    /// `ev` of the conversation's own turn, come at `now`, as though a
    /// frame of the stream had brought it ([`Self::frame`]).
    #[cfg(test)]
    pub(crate) fn event(&mut self, ev: &LoopEvent, now: std::time::Instant) {
        if self.json {
            return self.json_line(ev);
        }
        self.status.on(ev, now);
        self.turn_event(ev);
    }

    /// `ev` of the conversation's own turn, the turn's status already moved
    /// by it ([`TurnStatus::on_frame`](super::TurnStatus::on_frame)).
    pub(super) fn turn_event(&mut self, ev: &LoopEvent) {
        match ev {
            LoopEvent::TurnEnd {
                stop_reason, error, ..
            } => self.report_end(Status::ended(*stop_reason, error.as_deref())),
            _ => self.report_phase(),
        }
        self.draw_event(ev);
    }

    /// `ev`, the event of a message the conversation held before this
    /// terminal followed its stream (`haest attach`'s first frame, from a
    /// `history` reply): drawn as it was, while no turn runs for it, so the
    /// spinner, the terminal's status and the pane's rows stay as they are.
    #[cfg(any(feature = "daemon", test))]
    pub(crate) fn earlier(&mut self, ev: &LoopEvent) {
        if !self.json {
            self.draw_event(ev);
        }
    }

    /// What `ev` writes on the screen.
    fn draw_event(&mut self, ev: &LoopEvent) {
        if let LoopEvent::ThinkingDelta { text } = ev {
            return self.think(text);
        }
        // Whatever the turn does next ends its thought.
        self.end_thinking();
        match ev {
            LoopEvent::TextDelta { text } => {
                self.streamed = true;
                self.answer(text);
            }
            // The narration before the call is whole (what the drawing
            // holds of it is drawn) and ends its line: the spinner takes
            // the next row while the call is written and runs.
            LoopEvent::ToolCallStart { .. } => self.end_answer(),
            LoopEvent::ToolResult {
                call,
                output,
                duration_ms,
                ..
            } => self.tool_result(call, output, *duration_ms),
            LoopEvent::Guard { text } => self.note(Tone::Warning, &format!("! {text}")),
            LoopEvent::Assistant { message } => self.assistant(message),
            LoopEvent::User { message } if self.watching => self.user(&message.content),
            LoopEvent::User { message } => self.entered(&message.content),
            LoopEvent::TurnEnd {
                stop_reason,
                error,
                limit,
                end_status,
                ended_without_end_turn,
                ..
            } => {
                let note = haest::TurnOutcome::end_note_for(*end_status, *ended_without_end_turn);
                self.turn_end(*stop_reason, error.as_deref(), *limit, note);
            }
            // A model call shows in the spinner, the human typed the input,
            // and a kind newer than this terminal is not shown yet.
            _ => {}
        }
    }

    /// The model's answer, whole: written if its pieces were not seen, its
    /// line ended, and a failed model call said.
    fn assistant(&mut self, message: &AssistantMessage) {
        // Its pieces were not seen (a replay from the ring folds
        // them into the answer): the answer whole.
        if !std::mem::take(&mut self.streamed) {
            self.answer(&message.text());
        }
        // An answer is whole: the next one (a turn a hook kept going)
        // starts on its own line.
        self.end_answer();
        if let Some(err) = &message.error_message {
            self.note(Tone::Error, &format!("model call failed: {err}"));
            if let Some(remedy) = message.error_kind.and_then(crate::remedy::fault) {
                self.note(Tone::Dim, remedy);
            }
        }
        self.shown_error = message.error_message.clone();
    }

    /// `input` entered the conversation a watcher watches: drawn as the
    /// human's turn, or a dim line where that is not drawn, unless this
    /// terminal typed it ([`Self::own_input`]).
    fn user(&mut self, input: &str) {
        let text = anvil::as_sent(input);
        if !self.own_input(input) && !self.echo(&text) {
            self.note(Tone::Dim, &format!("{PROMPT}{text}"));
        }
    }

    /// The turn ended for `stop_reason`, with `error` if any: the answer
    /// ends its line, then what [`Ending`] says of it: a failure unless the
    /// model call's failure already said it (an error), haest's stop text
    /// (a warning), how a message goes on (dim). An interrupt is a warning
    /// that says only that. Then the declared end status, when it needs
    /// the person (blocked, needs input, or an implicit end).
    fn turn_end(
        &mut self,
        stop_reason: StopReason,
        error: Option<&str>,
        limit: Option<Limit>,
        end_note: Option<&'static str>,
    ) {
        self.end_answer();
        let shown = self.shown_error.take();
        let ending = Ending::of(stop_reason, error, limit);
        match ending.text {
            EndText::Failed(e) if shown.as_deref() != Some(e) => {
                self.note(Tone::Error, &format!("turn failed: {e}"));
            }
            EndText::Failed(_) | EndText::Unsaid => {}
            EndText::Stopped(e) => self.note(Tone::Warning, e),
        }
        if let Some(hint) = ending.hint {
            self.note(Tone::Dim, hint);
        }
        if stop_reason == StopReason::Aborted {
            self.note(Tone::Warning, "interrupted");
        }
        if let Some(note) = end_note {
            self.note(Tone::Warning, note);
        }
    }
}

/// What a person is told of a turn's end beside its answer, by one rule
/// wherever haest-cli tells it (the conversation's terminal, `haest ctl
/// send`): what it says of the turn's error, then how to go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ending<'a> {
    /// What it says of the turn's error.
    pub(crate) text: EndText<'a>,
    /// How a person goes on, after `text`, when a turn cap stopped the
    /// turn ([`Limit::next_turn_hint`]): a message starts a new turn.
    pub(crate) hint: Option<&'static str>,
}

/// What a turn's end says of its error ([`TurnOutcome::error`](haest::TurnOutcome::error)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndText<'a> {
    /// The turn failed ([`StopReason::Error`]): what failed, which the line
    /// says failed.
    Failed(&'a str),
    /// A cap, the budget or a threshold with a limit stopped it: haest's
    /// stop text, which says so itself (`Turn stopped: ...`), shown as it
    /// is, as haest-acp and haest-gui show it. A threshold with none ends
    /// the turn `Error`: [`Failed`](Self::Failed).
    Stopped(&'a str),
    /// Nothing: the turn carries no error, or it was interrupted, whose text
    /// no front end shows.
    Unsaid,
}

impl<'a> Ending<'a> {
    /// A turn's end for `stop_reason`, with `error` and `limit` as its
    /// `turn_end` carries them.
    pub(crate) fn of(
        stop_reason: StopReason,
        error: Option<&'a str>,
        limit: Option<Limit>,
    ) -> Self {
        let text = match (error, stop_reason) {
            (Some(e), StopReason::Error) => EndText::Failed(e),
            (Some(_), StopReason::Aborted) | (None, _) => EndText::Unsaid,
            (Some(e), _) => EndText::Stopped(e),
        };
        let hint = limit.and_then(|l| l.next_turn_hint());
        Self { text, hint }
    }
}
