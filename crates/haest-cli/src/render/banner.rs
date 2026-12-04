//! The banner the conversation opens with, as Claude Code's: haest's name
//! in bold and its version, then on short rows of their own the model with
//! its effort and the workspace, where haest works and on which branch, and
//! how to get help or leave (PLAN D85). The session's id is not in it: the
//! quit says how to resume (`repl.rs`).

use std::io::Write;

use super::{Renderer, tool::Block};
use crate::markdown::{DIM, Line, Modifier, Span, Style};

/// What the banner says of the conversation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Welcome {
    /// `provider:model`.
    pub(crate) model: String,
    /// The reasoning effort's word; None: the model's own default.
    pub(crate) effort: Option<String>,
    /// The workspace mode's word (`sandbox`, `real`).
    pub(crate) workspace: String,
    /// Messages a resumed conversation brought back.
    pub(crate) restored: usize,
}

/// What the banner's last row says.
const HINT: &str = "/help for commands · Ctrl+D to quit";

impl<O: Write, E: Write> Renderer<O, E> {
    /// The banner, a block of its own.
    pub(crate) fn banner(&mut self, welcome: &Welcome) {
        if self.json {
            return;
        }
        let rows = banner_rows(welcome, self.place.as_ref().map(crate::place::Place::line));
        self.put_block(Block { rows, whole: None });
    }
}

/// The banner's rows, after a blank one: at `place` when it is known.
fn banner_rows(welcome: &Welcome, place: Option<String>) -> Vec<Line> {
    let dim = |text: String| Line::from(vec![Span::styled(text, DIM)]);
    let name = Line::from(vec![
        Span::styled("haest", Style::of(Modifier::BOLD)),
        Span::styled(format!(" {}", env!("CARGO_PKG_VERSION")), DIM),
    ]);
    let mut model = vec![welcome.model.clone()];
    model.extend(welcome.effort.clone());
    model.push(format!("{} workspace", welcome.workspace));
    if welcome.restored > 0 {
        let s = if welcome.restored == 1 { "" } else { "s" };
        model.push(format!("{} message{s} restored", welcome.restored));
    }
    let mut rows = vec![Line::default(), name, dim(model.join(" · "))];
    rows.extend(place.map(dim));
    rows.push(dim(HINT.to_owned()));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::screen::Tty;

    fn welcome() -> Welcome {
        Welcome {
            model: "anthropic:claude-haiku-5-5".into(),
            effort: Some("low".into()),
            workspace: "real".into(),
            restored: 0,
        }
    }

    /// Name and version, then the model with its effort and the workspace,
    /// then where, then the hint: short rows, no session id.
    #[test]
    fn the_banner_is_short_rows_of_what_the_conversation_is() {
        let rows: Vec<String> = banner_rows(&welcome(), Some("~/p/work (main)".into()))
            .iter()
            .map(Line::text)
            .collect();
        let version = format!("haest {}", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            rows,
            [
                "",
                version.as_str(),
                "anthropic:claude-haiku-5-5 · low · real workspace",
                "~/p/work (main)",
                HINT,
            ]
        );
        let resumed = Welcome {
            effort: None,
            restored: 12,
            ..welcome()
        };
        let rows = banner_rows(&resumed, None);
        assert_eq!(
            rows[2].text(),
            "anthropic:claude-haiku-5-5 · real workspace · 12 messages restored"
        );
        assert_eq!(rows.len(), 4);
    }

    /// Into a pipe, and with `NO_COLOR`, the banner is its text: bold and
    /// dim are no colour, so `NO_COLOR` keeps them; a pipe gets none.
    #[test]
    fn the_banner_is_plain_where_styles_do_not_show() {
        let tty = Tty::default();
        let (out, err) = tty.pipes();
        let mut r = Renderer::new(out, err, false, false);
        r.banner(&welcome());
        let shown = tty.err();
        assert!(!shown.contains('\x1b'), "{shown:?}");
        assert!(shown.starts_with("\nhaest "), "{shown:?}");

        let tty = Tty::default();
        let (out, err) = tty.pipes();
        let mut r = Renderer::new(out, err, false, true).with_no_color(true);
        r.banner(&welcome());
        let shown = tty.err();
        assert!(!shown.contains("[3"), "no colour: {shown:?}");
        assert!(shown.contains("\x1b[1mhaest"), "{shown:?}");
    }
}
