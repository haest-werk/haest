//! A status row fitted to its width: a left side and a right side, what
//! does not fit left out, a side too long cut where it says least.

use ratatui_core::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// The fewest columns between a row's left side and its right.
const APART: usize = 2;

/// `left` at a row's start and `right` at its end, `width` wide; with no
/// room for both, `left` alone, cut by `cut` where it is too long.
pub(super) fn sides(
    left: &str,
    right: &str,
    width: usize,
    cut: fn(&str, usize) -> String,
) -> Line<'static> {
    if !right.is_empty()
        && let Some(both) = beside(left, &[Span::styled(right.to_owned(), dim())], width)
    {
        return both;
    }
    Line::from(Span::styled(cut(left, width), dim()))
}

/// `left`, dim, at a row's start and `right` at its end, at least
/// [`APART`] columns between them, `width` wide: None when they do not
/// fit side by side.
pub(super) fn beside(left: &str, right: &[Span<'static>], width: usize) -> Option<Line<'static>> {
    let wide: usize = right.iter().map(Span::width).sum();
    let gap = width.checked_sub(left.width() + wide)?;
    if gap < APART {
        return None;
    }
    let mut spans = vec![Span::styled(format!("{left}{:gap$}", ""), dim())];
    spans.extend(right.iter().cloned());
    Some(Line::from(spans))
}

/// `left` at a row's start, cut by `cut` to leave `kept` its room at the
/// end, `width` wide: `kept` shows whenever the row holds it.
pub(super) fn keeping(
    left: &str,
    kept: Span<'static>,
    width: usize,
    cut: fn(&str, usize) -> String,
) -> Line<'static> {
    let room = width.saturating_sub(kept.width() + APART);
    // A side cut to a column or two says nothing.
    let left = if room > 2 {
        cut(left, room)
    } else {
        String::new()
    };
    let text = cut_end(&kept.content, width);
    let kept = Span::styled(text, kept.style);
    beside(&left, std::slice::from_ref(&kept), width).unwrap_or_else(|| Line::from(kept))
}

/// `text` in `width` columns: its start, then `…`.
pub(super) fn cut_end(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        kept.push(c);
        used += w;
    }
    kept + "…"
}

/// `text` in `width` columns: `…`, then its end (a path's last directory
/// and its branch say most).
pub(super) fn cut_start(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        kept.push(c);
        used += w;
    }
    std::iter::once('…').chain(kept.into_iter().rev()).collect()
}

/// The rows' style: they are about the work, never the work itself.
pub(super) fn dim() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}
