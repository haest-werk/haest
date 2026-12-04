use ratatui_core::{
    buffer::Cell,
    style::{Color, Modifier},
};
use ratatui_crossterm::CrosstermBackend;

/// A bold red cell and a dim one after it.
fn cells() -> [Cell; 2] {
    let mut bold = Cell::new("a");
    bold.set_fg(Color::Red).modifier = Modifier::BOLD;
    let mut dim = Cell::new("b");
    dim.modifier = Modifier::DIM;
    [bold, dim]
}

/// Each SGR sequence `out` holds, its parameters.
fn sgr(out: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(out)
        .split('\x1b')
        .filter_map(|seq| seq.strip_prefix('[')?.split_once('m'))
        .map(|(codes, _)| codes.to_owned())
        .collect()
}

/// With `NO_COLOR`, the cells are drawn with their modifiers and no
/// colour, and nothing in between resets those modifiers.
#[test]
fn with_no_color_cells_keep_their_modifiers_and_lose_their_colour() {
    let mut written = Vec::new();
    let cells = cells();
    let at = cells
        .iter()
        .enumerate()
        .map(|(x, c)| (u16::try_from(x).unwrap(), 0, c));
    super::draw(&mut CrosstermBackend::new(&mut written), at, true).unwrap();
    let text = String::from_utf8_lossy(&written);
    let before_b = &written[..text.find('b').unwrap()];
    let codes = sgr(before_b);
    assert!(
        codes.iter().any(|c| c == "1"),
        "bold: {codes:?} in {text:?}"
    );
    assert!(
        codes.iter().all(|c| !c.is_empty()
            && !c.starts_with(';')
            && c.split(';')
                .all(|n| !matches!(n.parse::<u8>(), Ok(30..=49 | 90..=107)))),
        "no colour and no reset: {codes:?} in {text:?}"
    );
}
