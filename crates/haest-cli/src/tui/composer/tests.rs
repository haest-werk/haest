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
    let mut line = DefaultEditor::new().unwrap();
    line.add_history_entry("from the line prompt").unwrap();
    line.save_history(&file).unwrap();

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

mod clusters;
