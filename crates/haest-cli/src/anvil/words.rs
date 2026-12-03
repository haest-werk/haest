//! What a block takes, in words: the same on its frame (`draw`) and in
//! its question (`question`).

use anvil_md::{Block, Bound, Field, FieldType};

/// How many rows a block takes: `pick one`, `pick 2`, `pick 1 to 3`.
pub(super) fn picks(block: &Block) -> String {
    if !block.is_multi() {
        return "pick one".into();
    }
    let rows = block.options.len();
    let (min, max) = block.pick_bounds();
    let count = |n: i64| usize::try_from(n.max(0)).unwrap_or(usize::MAX).min(rows);
    let (min, max) = (count(min), max.map_or(rows, count));
    if min == max {
        format!("pick {min}")
    } else {
        format!("pick {min} to {max}")
    }
}

/// What a field takes: its type (none for plain text), its range and an
/// example.
pub(super) fn about(field: &Field) -> Vec<String> {
    let kind = match field.kind {
        FieldType::Text => None,
        FieldType::LongText => Some("text"),
        FieldType::Bool => Some("y or n"),
        FieldType::Secret => Some("hidden"),
        FieldType::Url => Some("an http(s) URL"),
        FieldType::Date => Some("a date, YYYY-MM-DD"),
        other => Some(other.as_str()),
    };
    let mut about: Vec<String> = kind.into_iter().map(str::to_owned).collect();
    let (min, max) = (field.checks.min.as_ref(), field.checks.max.as_ref());
    let unit = match min.or(max) {
        Some(Bound::Length { .. }) => " characters",
        _ => "",
    };
    about.extend(match (min.map(Bound::raw), max.map(Bound::raw)) {
        (Some(min), Some(max)) => Some(format!("{min} to {max}{unit}")),
        (Some(min), None) => Some(format!("at least {min}{unit}")),
        (None, Some(max)) => Some(format!("at most {max}{unit}")),
        (None, None) => None,
    });
    let example = field
        .placeholder
        .as_deref()
        .filter(|p| !p.trim().is_empty());
    about.extend(example.map(|p| format!("e.g. {p}")));
    about
}
