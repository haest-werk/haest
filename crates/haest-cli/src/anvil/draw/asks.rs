//! What the blocks a human answers draw in their frame: the rows to pick,
//! each with the number typed to pick it, `recommended` on the one the
//! agent would pick (marked, never picked: §4.1.1) and `destructive` on a
//! `!` row; the fields to fill; the dials to set, the starting notch in
//! brackets.

use anvil_md::{Block, FieldType, Kind, OptionRow, safe_color, safe_font, safe_url};

use super::{DIM, Frame, Row};
use crate::{
    anvil::words::{about, picks},
    markdown::{Span, Style, one_line, openable},
    palette,
};

/// The row the agent would pick.
fn picked() -> Style {
    Style::fg(palette::current().success)
}

/// A row that cannot be undone.
fn destructive() -> Style {
    Style::fg(palette::current().error)
}

/// `block`'s rows, fields or dials into `frame`; what its head says.
pub(super) fn body(frame: &mut Frame, block: &Block) -> Vec<Span> {
    let how = match block.kind {
        Kind::Input => {
            fields(frame, block);
            match block.fields.len() {
                1 => "1 field".to_owned(),
                n => format!("{n} fields"),
            }
        }
        Kind::Scale => {
            dials(frame, block);
            format!("1 to {}", block.steps())
        }
        _ => {
            rows(frame, block);
            picks(block)
        }
    };
    vec![Span::styled(
        format!("{} · {how}", block.kind.as_str()),
        DIM,
    )]
}

fn rows(frame: &mut Frame, block: &Block) {
    let recommended = block.recommended();
    let digits = block.options.len().to_string().len();
    let rows = block.options.iter().enumerate().map(|(i, row)| {
        let number = format!("{:>digits$}  ", i + 1);
        let lead = if row.danger {
            Span::styled(number, destructive())
        } else {
            Span::plain(number)
        };
        let hint = row.hint.as_deref().map(one_line).unwrap_or_default();
        let mut rest = vec![Span::styled(hint, DIM)];
        rest.extend(face(row));
        if recommended == Some(row.value.as_str()) {
            rest.push(Span::styled("recommended", picked()));
        }
        if row.danger {
            rest.push(Span::styled("destructive", destructive()));
        }
        Row::new(lead, Span::plain(one_line(&row.label)), rest)
    });
    frame.rows(rows.collect());
}

/// What a gallery card shows that a terminal cannot: its image as a link,
/// its swatch as the colors' codes, its typeface by name. Only what the
/// spec's allowlists pass (§8.3).
fn face(row: &OptionRow) -> Vec<Span> {
    let mut face = Vec::new();
    if let Some(url) = row.img.as_deref().and_then(safe_url) {
        let mut span = Span::styled(one_line(url), DIM);
        span.link = openable(url).then(|| url.to_owned());
        face.push(span);
    }
    let colors: Vec<&str> = row.swatch.iter().filter_map(|c| safe_color(c)).collect();
    if !colors.is_empty() {
        face.push(Span::styled(colors.join(" "), DIM));
    }
    if let Some(font) = row.font.as_deref().and_then(safe_font) {
        face.push(Span::styled(format!("font {}", one_line(font)), DIM));
    }
    face
}

fn fields(frame: &mut Frame, block: &Block) {
    let on = block.defaulted();
    let rows = block.fields.iter().map(|field| {
        let mut label = one_line(&field.label);
        if field.required {
            label.push('*');
        }
        let mut about = about(field);
        if field.kind == FieldType::Bool && on.contains(&field.name.as_str()) {
            about.push("on".into());
        }
        let about = Span::styled(one_line(&about.join(" · ")), DIM);
        Row::new(Span::plain(""), Span::plain(label), [about])
    });
    frame.rows(rows.collect());
}

fn dials(frame: &mut Frame, block: &Block) {
    let steps = block.steps();
    let rows = block.dials.iter().map(|dial| {
        let notches: Vec<String> = (1..=steps)
            .map(|n| {
                if n == dial.value {
                    format!("[{n}]")
                } else {
                    n.to_string()
                }
            })
            .collect();
        let track = Span::plain(notches.join(" "));
        Row::new(
            Span::plain(""),
            Span::plain(one_line(&dial.left)),
            [track, Span::plain(one_line(&dial.right))],
        )
    });
    frame.rows(rows.collect());
}
