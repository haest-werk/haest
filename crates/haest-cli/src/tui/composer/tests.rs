use ratatui_core::{buffer::Buffer, layout::Rect};
use rustyline::DefaultEditor;

use super::*;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn plain(code: KeyCode) -> KeyEvent {
    key(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    key(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn typed(composer: &mut Composer, text: &str) {
    for c in text.chars() {
        composer.edit(plain(KeyCode::Char(c)));
    }
}

/// The line prompt's keys edit where the caret is: typing, moving by
/// character and word, cutting to either end and the word before.
#[test]
fn the_line_prompts_keys_edit_at_the_caret() {
    let mut c = Composer::new(None);
    typed(&mut c, "fix the test");
    c.edit(key(KeyCode::Left, KeyModifiers::ALT));
    c.edit(plain(KeyCode::Backspace));
    typed(&mut c, " flaky ");
    assert_eq!(c.text(), "fix the flaky test");
    c.edit(ctrl('e'));
    c.edit(ctrl('w'));
    assert_eq!(c.text(), "fix the flaky ");
    c.edit(ctrl('a'));
    c.edit(plain(KeyCode::Delete));
    typed(&mut c, "F");
    assert_eq!(c.text(), "Fix the flaky ");
    c.edit(ctrl('k'));
    assert_eq!(c.text(), "F");
    c.edit(ctrl('e'));
    c.edit(ctrl('u'));
    assert!(c.is_empty());
}

/// Shift+Enter, Alt+Enter and Ctrl+J start a new line; Up and Down move
/// between the lines, keeping the column.
#[test]
fn a_message_takes_several_lines() {
    let mut c = Composer::new(None);
    typed(&mut c, "one");
    c.edit(key(KeyCode::Enter, KeyModifiers::SHIFT));
    typed(&mut c, "two");
    c.edit(key(KeyCode::Enter, KeyModifiers::ALT));
    typed(&mut c, "three");
    c.edit(ctrl('j'));
    assert_eq!(c.text(), "one\ntwo\nthree\n");
    c.edit(plain(KeyCode::Up));
    c.edit(plain(KeyCode::Up));
    c.edit(plain(KeyCode::Home));
    c.edit(plain(KeyCode::Right));
    c.edit(plain(KeyCode::Up));
    typed(&mut c, "-");
    assert_eq!(c.text(), "o-ne\ntwo\nthree\n");
    c.edit(plain(KeyCode::Down));
    typed(&mut c, "+");
    assert_eq!(c.text(), "o-ne\ntw+o\nthree\n");
}

/// A paste goes in as typed, its line ends newlines whatever the terminal
/// sent.
#[test]
fn a_paste_keeps_its_lines() {
    let mut c = Composer::new(None);
    typed(&mut c, "see ");
    c.insert("a\r\nb\rc\n");
    assert_eq!(c.text(), "see a\nb\nc\n");
}

/// Up on the first line goes back through the history, newest first; Down
/// past the newest gives back the text being written.
#[test]
fn up_and_down_walk_the_history_and_back_to_the_draft() {
    let mut c = Composer::new(None);
    c.remember("first");
    c.remember("second");
    typed(&mut c, "draft");
    c.edit(plain(KeyCode::Up));
    assert_eq!(c.text(), "second");
    c.edit(plain(KeyCode::Up));
    assert_eq!(c.text(), "first");
    c.edit(plain(KeyCode::Up));
    assert_eq!(c.text(), "first", "nothing older");
    c.edit(plain(KeyCode::Down));
    c.edit(plain(KeyCode::Down));
    assert_eq!(c.text(), "draft");
    assert_eq!(c.take(), "draft");
    assert!(c.is_empty());
}

/// The history file is the line prompt's: what one saves, the other reads.
#[test]
fn the_history_file_is_the_line_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history");
    crate::history::save(&mut vec!["from the line prompt".to_owned()], &file).unwrap();

    let mut c = Composer::new(Some(&file));
    c.edit(plain(KeyCode::Up));
    assert_eq!(c.text(), "from the line prompt");
    c.remember("from the pane");
    c.save(&file);

    let mut again = DefaultEditor::new().unwrap();
    again.load_history(&file).unwrap();
    let kept: Vec<String> = again.history().iter().cloned().collect();
    assert_eq!(kept, ["from the line prompt", "from the pane"]);
}

/// The lines in the history file at `file`, as a prompt loads them.
fn saved(file: &Path) -> Vec<String> {
    let mut lines = FileHistory::new();
    lines.load(file).unwrap();
    lines.iter().cloned().collect()
}

/// A history file with `h` in it, and two haests started on it.
fn two_haests(file: &Path) -> (Composer, Composer) {
    let mut first = Composer::new(None);
    first.remember("h");
    first.save(file);
    (Composer::new(Some(file)), Composer::new(Some(file)))
}

/// Every haest saves to the one history file: a haest that quits with
/// nothing new leaves the lines another saved since they both started.
#[test]
fn quitting_with_nothing_new_keeps_another_haests_lines() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history");
    let (mut a, mut b) = two_haests(&file);
    b.remember("x");
    b.save(&file);
    a.save(&file);
    assert_eq!(saved(&file), ["h", "x"]);
}

/// Two haests that both add lines: the file holds what was there, then the
/// lines of the one that saved first, then the other's.
#[test]
fn two_haests_lines_are_merged_in_the_order_they_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history");
    let (mut a, mut b) = two_haests(&file);
    a.remember("a1");
    b.remember("b1");
    b.remember("b2");
    b.save(&file);
    a.save(&file);
    assert_eq!(saved(&file), ["h", "b1", "b2", "a1"]);
}

/// Tab completes a slash command: the one it names, with a space after it;
/// with several, as far as they agree; nothing in the middle of a line.
#[test]
fn tab_completes_a_slash_command() {
    let mut c = Composer::new(None);
    c.set_commands(vec!["compact".into(), "clear".into(), "changes".into()]);
    typed(&mut c, "/co");
    assert_eq!(c.completions(), ["compact"]);
    c.edit(plain(KeyCode::Tab));
    assert_eq!(c.text(), "/compact ");
    assert!(c.completions().is_empty());

    c.take();
    typed(&mut c, "/c");
    assert_eq!(c.completions().len(), 3);
    c.edit(plain(KeyCode::Tab));
    assert_eq!(c.text(), "/c", "they agree on no more");
    typed(&mut c, "h");
    c.edit(plain(KeyCode::Tab));
    assert_eq!(c.text(), "/changes ");

    c.take();
    typed(&mut c, "/cl x");
    c.edit(plain(KeyCode::Tab));
    assert_eq!(c.text(), "/cl x", "not a command's name");
}

/// `⚠️` takes two columns in the composer too, as the terminal draws it:
/// ten of them fill a row of twenty, and the other five go on the second.
#[test]
fn a_wide_emoji_takes_the_columns_the_terminal_gives_it() {
    let mut composer = Composer::new(None);
    composer.insert(&"\u{26a0}\u{fe0f}".repeat(15));
    // Two columns for the prompt, twenty for the text.
    assert_eq!(composer.layout(22).height(), 2);
}

/// A space of more than one byte ends a word too: a no-break space (what
/// Option+Space types on a Mac) or an ideographic one. Ctrl+W, Alt+B,
/// Ctrl+Left and Alt+Left stop after it.
#[test]
fn a_space_of_several_bytes_ends_a_word() {
    for space in ['\u{a0}', '\u{3000}'] {
        let mut c = Composer::new(None);
        c.insert(&format!("a{space}bc"));
        c.edit(ctrl('w'));
        assert_eq!(c.text(), format!("a{space}"), "Ctrl+W after {space:?}");
        let alt = KeyModifiers::ALT;
        let back = [
            key(KeyCode::Char('b'), alt),
            key(KeyCode::Left, KeyModifiers::CONTROL),
            key(KeyCode::Left, alt),
        ];
        for back in back {
            let mut c = Composer::new(None);
            c.insert(&format!("a{space}bc"));
            c.edit(back);
            typed(&mut c, "|");
            assert_eq!(c.text(), format!("a{space}|bc"), "{back:?}, {space:?}");
        }
    }
}

/// A tab goes to the next tab stop, every eight columns, as at the line
/// prompt: drawn as the spaces it takes, with the caret after it where it
/// is drawn, and Up and Down count it so.
#[test]
fn a_tab_goes_to_the_next_stop() {
    let mut c = Composer::new(None);
    c.insert("a\tb");
    let area = Rect::new(0, 0, 22, 1);
    let mut buf = Buffer::empty(area);
    let at = c.layout(22).render(area, &mut buf);
    // Two columns for the prompt: `b` at the text's eighth column.
    assert_eq!(buf[(10, 0)].symbol(), "b", "b after the stop");
    assert_eq!((at.x, at.y), (11, 0), "the caret after b");

    let mut c = Composer::new(None);
    c.insert("\tx\nabcdefghij");
    c.edit(plain(KeyCode::Home));
    for _ in 0..8 {
        c.edit(plain(KeyCode::Right));
    }
    c.edit(plain(KeyCode::Up));
    typed(&mut c, "|");
    assert_eq!(c.text(), "\t|x\nabcdefghij", "Up: eight columns in");
}

mod clusters;
