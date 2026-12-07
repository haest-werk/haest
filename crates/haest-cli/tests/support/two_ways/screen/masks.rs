//! What differs from run to run on a screen, masked, and nothing more: the
//! mascot beside the banner, a turn's clock, a tool call's time, a
//! spinner's phase and clock, a run's own paths and session ids.

use std::ops::Range;

use super::{Look, Row, Screen};
use crate::support::FOOTER;

/// Between the fields of a footer, a spinner's row, a tool call's header.
const BETWEEN: &str = " · ";

/// `screen` with what differs from run to run masked: each text of `known`
/// as what it stands for (a run's home, its session's ids), any UUID, the
/// mascot's art (its rows of art alone gone, the cursor moved up with
/// them: each mascot is as tall as it is), a turn's clock, a spinner's
/// phase and clock, and a tool call's time, gone (drawn only from a
/// second up).
pub(crate) fn steady(mut screen: Screen, known: &[(String, &str)]) -> Screen {
    let banner = banner_rows(&screen);
    let mut art_alone = Vec::new();
    for (i, row) in screen.rows.iter_mut().enumerate() {
        for (text, mask) in known {
            row.replace(text, mask);
        }
        without_uuids(row);
        if banner.contains(&i) && !without_mascot(row) {
            art_alone.push(i);
        }
        untimed_footer(row);
        untimed_spinner(row);
        without_tool_time(row);
    }
    for &i in art_alone.iter().rev() {
        screen.rows.remove(i);
    }
    if let Some((row, _)) = &mut screen.cursor {
        *row -= art_alone.iter().filter(|&&i| i < *row).count();
    }
    screen
}

/// A block glyph, as the mascot is drawn in.
fn block(c: char) -> bool {
    ('\u{2580}'..='\u{259f}').contains(&c)
}

/// The banner's rows at the top: from the first that is not blank to the
/// next blank one, where any of them holds the mascot's art; else none.
fn banner_rows(screen: &Screen) -> Range<usize> {
    let blank = |row: &Row| row.text().trim().is_empty();
    let rows = &screen.rows;
    let start = rows
        .iter()
        .position(|row| !blank(row))
        .unwrap_or(rows.len());
    let end = rows[start..]
        .iter()
        .position(blank)
        .map_or(rows.len(), |n| start + n);
    let art = rows[start..end]
        .iter()
        .any(|row| row.text().chars().any(block));
    if art { start..end } else { 0..0 }
}

/// A banner row without the mascot (drawn anew each start, of a width of
/// its own) and the blanks before the banner's text, which is compared:
/// whether the row says anything beside the mascot.
fn without_mascot(row: &mut Row) -> bool {
    let cells = std::mem::take(&mut row.0).into_iter();
    let text: Vec<_> = cells
        .filter(|cell| !cell.text.chars().any(block))
        .skip_while(|cell| cell.text == " ")
        .collect();
    let said = !text.is_empty();
    *row = Row::plain("<mascot> ", Look::default());
    row.0.extend(text);
    said
}

/// A turn's footer (`✻ Worked for 1.6s · done 12:30 · 10 in / 2 out`)
/// without how long the turn took and when it was done.
fn untimed_footer(row: &mut Row) {
    let text = row.text();
    let Some(at) = text.find(FOOTER) else {
        return;
    };
    let mut start = at + FOOTER.len();
    let mut edits = Vec::new();
    for (i, field) in text[start..].split(BETWEEN).enumerate() {
        let range = start..start + field.len();
        if i == 0 {
            edits.push((range.clone(), "--"));
        } else if field.starts_with("done ") {
            edits.push((range.clone(), "done --:--"));
        }
        start = range.end + BETWEEN.len();
    }
    for (range, with) in edits.into_iter().rev() {
        row.splice(range, with);
    }
}

/// A spinner's row (`⠹ Bash sleep 29 12s · Ctrl+C to stop`) without its
/// phase and the clock after what runs. A row that starts with the blank
/// braille pattern (U+2800, a padding) is no spinner's.
fn untimed_spinner(row: &mut Row) {
    let text = row.text();
    let Some(frame) = text
        .chars()
        .next()
        .filter(|c| ('\u{2801}'..='\u{28ff}').contains(c))
    else {
        return;
    };
    // The clock is before the key, or last where the key had no room.
    let head = text.rfind(BETWEEN).map_or(text.as_str(), |at| &text[..at]);
    let clock = clock_at_end(head)
        .map(|start| start..head.len())
        .or_else(|| clock_at_end(&text).map(|start| start..text.len()));
    if let Some(clock) = clock {
        row.splice(clock, "<clock>");
    }
    row.splice(0..frame.len_utf8(), "<spinner>");
}

/// Where the clock that `s` ends with starts (`7s`, `2m 05s`, `1h 02m`).
fn clock_at_end(s: &str) -> Option<usize> {
    let counts = |word: &str, unit: char| {
        word.strip_suffix(unit)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut words = s.rsplit(' ');
    let last = words.next()?;
    let before = words.next().unwrap_or_default();
    let two =
        (counts(before, 'm') && counts(last, 's')) || (counts(before, 'h') && counts(last, 'm'));
    if two {
        Some(s.len() - last.len() - 1 - before.len())
    } else {
        counts(last, 's').then(|| s.len() - last.len())
    }
}

/// A finished tool call's header (`● Bash(x) · 2.5s`) without its time,
/// drawn only from a second up: one way may show it and the other not.
fn without_tool_time(row: &mut Row) {
    let text = row.text();
    if !text.trim_start().starts_with(['●', '✗']) {
        return;
    }
    let Some(at) = text.rfind(BETWEEN) else {
        return;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let took = text[at + BETWEEN.len()..]
        .strip_suffix('s')
        .and_then(|secs| secs.split_once('.'));
    if took.is_some_and(|(whole, tenths)| digits(whole) && digits(tenths)) {
        row.splice(at..text.len(), "");
    }
}

/// `row` with each UUID (8-4-4-4-12 hex digits) as `<id>`.
fn without_uuids(row: &mut Row) {
    const SHAPE: [usize; 5] = [8, 4, 4, 4, 12];
    let is_uuid = |s: &str| {
        let parts: Vec<&str> = s.split('-').collect();
        parts.len() == 5
            && parts
                .iter()
                .zip(SHAPE)
                .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let text = row.text();
    let mut found = Vec::new();
    let mut at = 0;
    while at + 36 <= text.len() {
        match text.get(at..at + 36).filter(|s| is_uuid(s)) {
            Some(_) => {
                found.push(at..at + 36);
                at += 36;
            }
            None => at += 1,
        }
    }
    for range in found.into_iter().rev() {
        row.splice(range, "<id>");
    }
}
