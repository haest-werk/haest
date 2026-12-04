//! What `/theme` draws (`repl/theme.rs` asks the questions): the themes,
//! numbered, and a sample in the palette haest draws in now, so a theme is
//! seen before it is kept. The sample is one short turn drawn as haest
//! draws one, in its order: the human's ask on its bar, the edit that
//! does it (its diff), the test run that fails after it, and the answer
//! that says why, with code in its prose and a code block.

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

/// The sample's ask.
const TURN: &str = "fix the typo in greet";

/// The file the sample edits.
const FILE: &str = "src/greet.rs";

/// The edit: the typo fixed.
const DIFF: &str = "@@ -1,3 +1,3 @@
 pub fn greet(name: &str) -> String {
-    format!(\"Helo, {name}!\")
+    format!(\"Hello, {name}!\")
 }
";

/// The test run after it: a test still expects the typo.
const TESTED: &str = "test tests::greets_by_name ... FAILED
assertion `left == right` failed
  left: \"Hello, Ada!\"
 right: \"Helo, Ada!\"
test result: FAILED. 0 passed; 1 failed";

/// The answer: what was done, why the test fails, and its fix.
const ANSWER: &str = "Fixed `Helo` in `greet`. `cargo test` fails now: \
`greets_by_name` still expects the typo. Its assertion should read:

```rust
assert_eq!(greet(\"Ada\"), \"Hello, Ada!\");
```";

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
        let look = Look {
            width: width + 1,
            palette: &palette,
            expand: "",
            place: None,
        };
        rows.extend(tool::block(&call("Edit", FILE), &edited(), 4, look).rows);
        rows.extend(tool::block(&call("Bash", "cargo test"), &failed(), 900, look).rows);
        rows.push(Line::default());
        let answer = markdown::lines(ANSWER, Lead::room((self.columns)()));
        rows.extend(Lead::default().set(answer));
        self.end_line();
        self.put_block(Block { rows, whole: None });
    }

    /// Color shows on stderr, where `/theme`'s sample goes: not `NO_COLOR`,
    /// and stderr takes styles or the TUI's pane is up.
    pub(crate) fn shows_color(&self) -> bool {
        !self.no_color && (self.color || self.pane.is_some())
    }

    /// haest draws in color anywhere: [`Renderer::shows_color`], or the
    /// answer drawn as markdown on stdout (`haest -p 2>/dev/null` at a
    /// terminal). Where it does, the `theme` setting is read
    /// (`palette::install`).
    pub(crate) fn draws_color(&self) -> bool {
        self.shows_color() || (!self.no_color && self.drawing.is_some())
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

/// The test run that failed, as Bash answers.
fn failed() -> ToolOutput {
    let mut out = ToolOutput::text(TESTED);
    out.is_error = true;
    out.with_result(json!({"kind": "shell", "stdout": TESTED, "stderr": "", "exitCode": 101}))
}

#[cfg(test)]
mod tests;
