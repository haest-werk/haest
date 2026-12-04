//! What `/theme` draws (`repl/theme.rs` asks the questions): the themes,
//! numbered, and a sample in the palette haest draws in now, so a theme is
//! seen before it is kept. The sample is a short exchange drawn as haest
//! draws one: the human's turn on its bar, an answer with code in its
//! prose and a code block, an edit's diff, and a command that failed.

use std::io::Write;

use haest::{ToolCall, ToolOutput};
use serde_json::json;
use unicode_width::UnicodeWidthStr;

use super::{
    Lead, Renderer,
    echo::echo_rows,
    tool::{self, Block, Look},
};
use crate::{
    markdown::{self, Color, DIM, Line, Modifier, Span, Style},
    palette::{self, Ground, Listed, Source},
};

/// The sample's turn.
const TURN: &str = "fix the typo in greet";

/// The sample's answer: code in the prose, and a code block.
const ANSWER: &str = "Fixed the typo in `greet`, which counts its calls now:

```rust
/// Greets `name`.
fn greet(name: &str) -> String {
    let count = 1; // calls so far
    format!(\"Hello, {name}! ({count})\")
}
```";

/// The sample's edit of that code: a word fixed, a line added.
const DIFF: &str = "@@ -1,3 +1,4 @@
 fn greet(name: &str) -> String {
-    format!(\"Helo, {name}!\")
+    let count = 1; // calls so far
+    format!(\"Hello, {name}! ({count})\")
 }
";

/// The file the sample edits.
const FILE: &str = "src/greet.rs";

/// Between two columns of the list.
const GUTTER: usize = 3;

impl<O: Write, E: Write> Renderer<O, E> {
    /// The themes in `groups` ([`listing`]), `current` the one drawn in
    /// now, `mine` where the human's own go, as the terminal shows it.
    pub(crate) fn themes(&mut self, groups: &[(Ground, Vec<Listed>)], current: &str, mine: &str) {
        let width = (self.columns)().saturating_sub(1);
        let accent = palette::current().accent;
        let rows = listing(groups, current, mine, width, accent);
        self.end_line();
        self.put_block(Block { rows, whole: None });
    }

    /// The sample, in the palette haest draws in now, under a line that
    /// names it.
    pub(crate) fn sample(&mut self) {
        let palette = palette::current();
        let width = (self.columns)().saturating_sub(1).max(20);
        let mut rows = vec![
            Line::default(),
            Line::from(vec![Span::styled(
                format!("{} looks like this:", palette.name()),
                DIM,
            )]),
            Line::default(),
        ];
        rows.extend(echo_rows(TURN, width, &palette));
        rows.push(Line::default());
        let answer = markdown::lines(ANSWER, Lead::room((self.columns)()));
        rows.extend(Lead::default().set(answer));
        let look = Look {
            width: width + 1,
            palette: &palette,
            expand: "",
            place: None,
        };
        rows.extend(tool::block(&call("Edit", FILE), &edited(), 4, look).rows);
        rows.extend(tool::block(&call("Bash", "cargo test"), &failed(), 900, look).rows);
        self.end_line();
        self.put_block(Block { rows, whole: None });
    }

    /// Color shows on this terminal: not `NO_COLOR`, and stderr takes
    /// styles or the TUI's pane is up.
    pub(crate) fn shows_color(&self) -> bool {
        !self.no_color && (self.color || self.pane.is_some())
    }
}

/// What `/theme` lists the themes of `ground` under.
fn label(ground: Ground) -> &'static str {
    match ground {
        Ground::Terminal => "Your terminal's colors",
        Ground::Dark => "Dark",
        Ground::Light => "Light",
        Ground::Unread => "Cannot be read",
    }
}

/// The themes in `groups`, each group under its dim label, numbered from
/// 1 across the groups in columns `width` wide, `current` in bold
/// `accent`; then the human's own, from `mine`, or that theirs go there.
fn listing(
    groups: &[(Ground, Vec<Listed>)],
    current: &str,
    mine: &str,
    width: usize,
    accent: Color,
) -> Vec<Line> {
    let marked = Style::fg(accent).add(Modifier::BOLD);
    let style = |l: &Listed| {
        if l.name == current {
            marked
        } else {
            Style::default()
        }
    };
    let all: Vec<&Listed> = groups.iter().flat_map(|(_, group)| group).collect();
    let cells = Cells::of(&all, width);
    let mut rows = Vec::new();
    let mut first = 0;
    for (ground, group) in groups {
        rows.push(Line::default());
        rows.push(Line::from(vec![Span::styled(label(*ground), DIM)]));
        rows.extend(cells.grid(group, first, style));
        first += group.len();
    }
    let yours: Vec<&str> = all
        .iter()
        .filter(|l| matches!(l.source, Source::File(_)))
        .map(|l| l.name.as_str())
        .collect();
    let said = match yours.as_slice() {
        [] => format!("Add your own as .tmTheme files in {mine}."),
        names => format!("Your own, from {mine}: {}.", names.join(", ")),
    };
    rows.push(Line::default());
    rows.push(Line::from(vec![Span::styled(said, DIM)]));
    rows
}

/// How every group's names are laid out, one shape for all, so their
/// columns line up: a number `digits` wide, cells `widest` wide, as many
/// columns as the width holds.
struct Cells {
    digits: usize,
    widest: usize,
    columns: usize,
}

impl Cells {
    /// The shape for `all` the names listed, at `width` columns.
    fn of(all: &[&Listed], width: usize) -> Self {
        let digits = all.len().to_string().len();
        let widest = all.iter().enumerate();
        let widest = widest.map(|(i, l)| cell(digits, i, l).width()).max();
        let widest = widest.unwrap_or(0);
        Self {
            digits,
            widest,
            columns: (width / (widest + GUTTER)).max(1),
        }
    }

    /// `group`'s names, numbered on from `first` (0: from 1), down each
    /// column then across; each in its `style`.
    fn grid(&self, group: &[Listed], first: usize, style: impl Fn(&Listed) -> Style) -> Vec<Line> {
        let height = group.len().div_ceil(self.columns);
        (0..height)
            .map(|row| {
                let mut spans = Vec::new();
                let column = group.iter().enumerate().skip(row).step_by(height.max(1));
                for (i, l) in column {
                    let text = cell(self.digits, first + i, l);
                    let pad = self.widest + GUTTER - text.width();
                    spans.push(Span::styled(text, style(l)));
                    spans.push(Span::plain(" ".repeat(pad)));
                }
                spans.pop();
                Line::from(spans)
            })
            .collect()
    }
}

/// `l`, the `i`th listed from 0, as its cell says it, its number `digits`
/// wide: `12 dracula`.
fn cell(digits: usize, i: usize, l: &Listed) -> String {
    format!("{:>digits$} {}", i + 1, l.name)
}

/// A call of `tool` whose input says `what` (the file it edits, the
/// command it runs).
fn call(tool: &str, what: &str) -> ToolCall {
    let key = if tool == "Bash" {
        "command"
    } else {
        "file_path"
    };
    ToolCall {
        id: "sample".into(),
        name: tool.into(),
        input: json!({ key: what })
            .as_object()
            .cloned()
            .unwrap_or_default(),
    }
}

/// The edit's result, as Edit answers.
fn edited() -> ToolOutput {
    ToolOutput::text(format!("Edited {FILE} (1 replacement)"))
        .with_result(json!({"kind": "diff", "path": FILE, "diff": DIFF}))
}

/// A command that failed, as Bash answers.
fn failed() -> ToolOutput {
    let stderr = "error[E0425]: cannot find value `name` in this scope";
    let mut out = ToolOutput::text(stderr);
    out.is_error = true;
    out.with_result(json!({"kind": "shell", "stdout": "", "stderr": stderr, "exitCode": 101}))
}

#[cfg(test)]
mod tests;
