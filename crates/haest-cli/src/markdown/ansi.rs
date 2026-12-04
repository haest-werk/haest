//! A [`Line`] as a terminal shows it: SGR codes for its styles, OSC 8 around
//! a span that links. The text in a span is inert already
//! ([`crate::render::inert`]): every escape this writes is haest's own.

use std::fmt::Write;

use super::line::{Color, Line, Modifier, Style};

/// `line` for a terminal, with OSC 8 hyperlinks when it opens them (`links`).
pub(crate) fn ansi(line: &Line, links: bool) -> String {
    let mut out = String::new();
    for span in &line.spans {
        let link = span.link.as_deref().filter(|_| links);
        if let Some(url) = link {
            let _ = write!(out, "\x1b]8;;{url}\x1b\\");
        }
        match sgr(span.style) {
            Some(codes) => {
                let _ = write!(out, "\x1b[{codes}m{}\x1b[0m", span.text);
            }
            None => out.push_str(&span.text),
        }
        if link.is_some() {
            out.push_str("\x1b]8;;\x1b\\");
        }
    }
    out
}

/// A URL a terminal may be handed in an OSC 8 link: http or https, and
/// printable ASCII only, so no ESC, BEL or space can end the sequence early
/// or start another. Any other is shown as text only.
pub(crate) fn openable(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.bytes().all(|b| b.is_ascii_graphic())
}

/// The SGR parameters for `style`; None for the default look.
fn sgr(style: Style) -> Option<String> {
    const MODIFIERS: [(Modifier, &str); 5] = [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::CROSSED_OUT, "9"),
    ];
    let mut codes: Vec<String> = MODIFIERS
        .iter()
        .filter(|(m, _)| style.add.contains(*m))
        .map(|(_, code)| (*code).to_owned())
        .collect();
    codes.extend(style.fg.map(|c| color(c, 30)));
    codes.extend(style.bg.map(|c| color(c, 40)));
    (!codes.is_empty()).then(|| codes.join(";"))
}

/// `c`'s SGR parameters, a foreground's from `base` 30, a background's
/// from 40: a named colour is `base` plus its number, the others take
/// `base + 8` (`38;5;n`, `48;2;r;g;b`).
fn color(c: Color, base: u8) -> String {
    let named = |n: u8| (base + n).to_string();
    match c {
        Color::Red => named(1),
        Color::Green => named(2),
        Color::Yellow => named(3),
        Color::Blue => named(4),
        Color::Magenta => named(5),
        Color::Cyan => named(6),
        Color::Indexed(n) => format!("{};5;{n}", base + 8),
        Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
    }
}
