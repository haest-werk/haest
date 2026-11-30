//! What a run printed, between the markers: as the model reads it, and whole.

use haest_core::{
    __private::spill_file,
    tool::{MAX_TOOL_OUTPUT, ToolContext, truncate_middle},
};

use super::{OUTPUT_BEGIN, OUTPUT_END};
use crate::{code::CODE_TOOL_NAME, vm::VmRun};

/// The value's share of the result (Claude Code's 30k of 40k, at haest's size).
const VALUE_CAP: usize = MAX_TOOL_OUTPUT * 3 / 4;
/// What stands in for the printout of a run that printed nothing.
const NOTHING: &str = "(nothing printed -- return a value or console.log what you want to see)";

/// The returned value's line, and whether the value was cut to fit it.
fn value_line(value: &str) -> (String, bool) {
    let (text, truncated) = truncate_middle(value, VALUE_CAP);
    let note = if truncated {
        format!(
            "\n[the returned value was {} characters; cut to {VALUE_CAP} -- return less]",
            value.chars().count()
        )
    } else {
        String::new()
    };
    (format!("→ {text}{note}"), truncated)
}

/// `text` with every fence marker in it made no marker (its `=` are `-`):
/// a run prints data it read, and a line of that data must not end the
/// fence, or the lines after it would read as haest's own.
fn unfenced(text: String) -> String {
    [OUTPUT_BEGIN, OUTPUT_END]
        .iter()
        .fold(text, |text, marker| {
            if text.contains(marker) {
                text.replace(marker, &marker.replace('=', "-"))
            } else {
                text
            }
        })
}

/// A run's printout: the console lines, see()'s labels and text, the
/// returned value and the uncaught error.
pub(crate) struct Printout {
    /// As the model reads it when it fits: the value held to its share,
    /// and no fence marker in it ([`unfenced`]).
    body: String,
    /// All of it, the value whole.
    whole: String,
    value_cut: bool,
    /// The run's cap dropped console output before there was a printout:
    /// `whole` is what was kept of it.
    dropped: bool,
}

impl Printout {
    /// `notes`: see()'s labels and text, in order.
    pub(crate) fn of(run: &VmRun, notes: &[String]) -> Self {
        let mut printed: Vec<String> = vec![run.logs.trim_end().to_string()];
        if run.logs_truncated {
            printed.push("[console output truncated]".into());
        }
        printed.extend(notes.iter().cloned());
        let at = printed.len();
        let mut value_cut = false;
        if let Some(v) = &run.value {
            let (line, cut) = value_line(v);
            printed.push(line);
            value_cut = cut;
        }
        if let Some(e) = &run.error {
            printed.push(format!("✗ Uncaught {e}"));
        }
        let joined = |lines: &[String]| {
            let kept: Vec<&str> = lines
                .iter()
                .map(String::as_str)
                .filter(|l| !l.is_empty())
                .collect();
            kept.join("\n")
        };
        let body = unfenced(joined(&printed));
        if let Some(v) = &run.value {
            printed[at] = format!("→ {v}");
        }
        Self {
            body,
            whole: joined(&printed),
            value_cut,
            dropped: run.logs_truncated,
        }
    }

    /// As the model reads it in `room` characters, and whether part of the
    /// whole was left out: the value cut to its share, or the printout to
    /// the room. The note that stands in for an empty printout is not a cut.
    pub(super) fn shown(&self, room: usize) -> (String, bool) {
        if self.body.is_empty() {
            return (NOTHING.to_string(), false);
        }
        let (shown, over) = truncate_middle(&self.body, room);
        (shown, over || self.value_cut)
    }

    /// The printout written to a file in the context's spill directory, and
    /// the line after the fence that says where, and whether the file is the
    /// whole of it. None with no spill directory: what was cut is gone.
    pub(super) async fn spill(&self, ctx: &ToolContext) -> Option<String> {
        let size = self.whole.chars().count();
        let what = if self.dropped {
            format!(
                "the printout as far as it was kept ({size} characters; console output past the run's cap is gone)"
            )
        } else {
            format!("the whole printout ({size} characters)")
        };
        match spill_file(&self.whole, CODE_TOOL_NAME, ctx).await {
            Ok(None) => None,
            Ok(Some(path)) => Some(format!(
                "[{what} is in {} -- Read it in pieces (offset/limit) or Grep it]",
                path.display()
            )),
            Err(e) => Some(format!("[{what} could not be saved: {e}]")),
        }
    }
}
