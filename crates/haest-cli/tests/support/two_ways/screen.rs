//! What a terminal shows of the bytes haest wrote to it, as text, and the
//! two ways' screens compared. Only what changes from run to run is masked
//! (the clock, a temp path, a session id, the mascot, a spinner's phase):
//! anything else that differs is a difference.

use std::num::NonZeroU16;

/// The terminal's size: columns and rows. Rows enough that a case's turns
/// stay on the screen.
pub(crate) const COLS: u16 = 100;
pub(crate) const ROWS: u16 = 60;

/// The line that ends a turn starts so.
pub(crate) const FOOTER: &str = "✻ Worked for ";

/// A terminal of [`COLS`] by [`ROWS`] that was sent `bytes`.
pub(crate) fn emulated(bytes: &str) -> vt100::Parser {
    let size = |n| NonZeroU16::new(n).expect("a terminal has rows and columns");
    let mut parser = vt100::Parser::new(size(ROWS), size(COLS), 10_000);
    parser.process(bytes.as_bytes());
    parser
}

/// What a terminal that was sent `bytes` shows, its scrollback then its
/// screen, a line per row: each row's trailing blanks and the screen's
/// trailing blank rows left out.
pub(crate) fn text_of(bytes: &str) -> String {
    let mut parser = emulated(bytes);
    let screen = parser.screen_mut();
    screen.set_scrollback(usize::MAX);
    let mut back = screen.scrollback();
    let mut rows = Vec::new();
    while back > 0 {
        screen.set_scrollback(back);
        let take = back.min(usize::from(ROWS));
        rows.extend(screen.rows(0, COLS).take(take));
        back -= take;
    }
    screen.set_scrollback(0);
    rows.extend(screen.rows(0, COLS));
    let rows: Vec<&str> = rows.iter().map(|r| r.trim_end()).collect();
    let end = rows
        .iter()
        .rposition(|r| !r.is_empty())
        .map_or(0, |i| i + 1);
    rows[..end].join("\n")
}

/// `shown` with what differs from run to run masked, row by row: the
/// mascot's art, a turn's clock, a tool call's time, a spinner's phase and
/// seconds, and every session id (`ids`, and any UUID).
pub(crate) fn steady(shown: &str, ids: &[String]) -> String {
    let mut text = shown.to_owned();
    for id in ids.iter().filter(|id| !id.is_empty()) {
        text = text.replace(id.as_str(), "<id>");
    }
    let rows: Vec<String> = text.split('\n').map(steady_row).collect();
    rows.join("\n")
}

fn steady_row(row: &str) -> String {
    let row = without_uuids(row);
    // The mascot is drawn anew each start; the banner's text beside it is
    // compared.
    if row.chars().any(|c| ('\u{2580}'..='\u{259f}').contains(&c)) {
        let text: String = row
            .chars()
            .filter(|c| !('\u{2580}'..='\u{259f}').contains(c))
            .collect();
        return format!("<mascot> {}", text.trim_start());
    }
    if let Some(at) = row.find(FOOTER) {
        let (before, rest) = row.split_at(at + FOOTER.len());
        let fields = rest.split(" · ").skip(1).map(|f| {
            if f.starts_with("done ") {
                "done --:--"
            } else {
                f
            }
        });
        let fields: Vec<&str> = std::iter::once("--").chain(fields).collect();
        return format!("{before}{}", fields.join(" · "));
    }
    // A spinner's phase, then what runs and for how long.
    let mut chars = row.chars();
    if chars
        .next()
        .is_some_and(|c| ('\u{2800}'..='\u{28ff}').contains(&c))
    {
        let rest: Vec<&str> = chars.as_str().split(' ').map(untimed).collect();
        return format!("<spinner>{}", rest.join(" "));
    }
    // A finished tool call's time, from a second up (`● Bash(x) · 2.5s`).
    if (row.starts_with('●') || row.starts_with('✗'))
        && let Some((call, took)) = row.rsplit_once(" · ")
        && untimed(took) != took
    {
        return format!("{call} · --s");
    }
    row
}

/// `word` as `--s` when it is a time in seconds (`1s`, `2.5s`).
fn untimed(word: &str) -> &str {
    let number = word.strip_suffix('s').unwrap_or_default();
    let digits = number.split_once('.').unwrap_or((number, "0"));
    let all = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if all(digits.0) && all(digits.1) {
        "--s"
    } else {
        word
    }
}

/// `row` with each UUID (8-4-4-4-12 hex digits) as `<id>`.
fn without_uuids(row: &str) -> String {
    const SHAPE: [usize; 5] = [8, 4, 4, 4, 12];
    let is_uuid = |s: &str| {
        let parts: Vec<&str> = s.split('-').collect();
        parts.len() == 5
            && parts
                .iter()
                .zip(SHAPE)
                .all(|(p, n)| p.len() == n && p.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let mut out = String::with_capacity(row.len());
    let mut rest = row;
    while !rest.is_empty() {
        if rest.len() >= 36 && rest.is_char_boundary(36) && is_uuid(&rest[..36]) {
            out.push_str("<id>");
            rest = &rest[36..];
        } else {
            let c = rest.chars().next().expect("not empty");
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// `shown` from the row that echoes the first line typed (`❯ <line>`) on:
/// what the keys did, without how the terminal was greeted (a case of its
/// own). All of it when no line was typed.
pub(crate) fn from_the_first_line_typed(shown: &str) -> &str {
    let mut at = 0;
    for row in shown.split_inclusive('\n') {
        if row
            .strip_prefix("❯ ")
            .is_some_and(|line| !line.trim().is_empty())
        {
            return &shown[at..];
        }
        at += row.len();
    }
    shown
}

/// The two ways' screens are the same; else a panic that names the first
/// row that differs, and shows both.
pub(crate) fn assert_same(one_process: &str, attached: &str) {
    if one_process == attached {
        return;
    }
    let (one, two): (Vec<&str>, Vec<&str>) = (
        one_process.split('\n').collect(),
        attached.split('\n').collect(),
    );
    let row = (0..one.len().max(two.len()))
        .find(|&i| one.get(i) != two.get(i))
        .expect("the screens differ, so a row does");
    let at = |rows: &[&str]| {
        rows.get(row)
            .map_or("(no row)".to_owned(), |r| format!("{r:?}"))
    };
    panic!(
        "the screens differ from row {}:\n  one process: {}\n  attached:    {}\n\
         ===== one process =====\n{one_process}\n===== attached =====\n{attached}\n=====",
        row + 1,
        at(&one),
        at(&two),
    );
}
