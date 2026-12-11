use std::sync::atomic::{AtomicBool, Ordering};

use rustyline::history::{FileHistory, History};

use super::*;

/// The mode of `file`, its permission bits only.
fn mode(file: &Path) -> u32 {
    std::fs::metadata(file).unwrap().permissions().mode() & 0o777
}

/// `lines`, as the lines a haest's history took.
fn new(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// The lines in the history file at `file`, as a prompt loads them.
fn saved(file: &Path) -> Vec<String> {
    let mut lines = FileHistory::new();
    lines.load(file).unwrap();
    lines.iter().cloned().collect()
}

/// What is saved loads back as it was, through rustyline's own reader (the
/// line prompt's and the composer's): backslashes, newlines and any
/// character. Once in the file, the new lines are taken.
#[test]
fn what_is_saved_loads_back_as_it_was() {
    let entries = [
        "plain",
        r"C:\Users\me",
        "two\nlines",
        r"a \n that is not a newline",
        "ends in a backslash\\",
        "\\\n\\",
        "café 👍🏽 日本語 \u{a0}",
    ];
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("history");
    let mut lines = new(&entries);
    save(&mut lines, &file).unwrap();
    assert_eq!(saved(&file), entries);
    assert!(lines.is_empty(), "taken");
}

/// The file is its owner's alone, made so or already there for anyone to
/// read; its dir is made if need be. With nothing new, no file is made.
#[test]
fn the_file_is_its_owners_alone() {
    let home = tempfile::tempdir().unwrap();
    let made = home.path().join("data/history");
    save(&mut Vec::new(), &made).unwrap();
    assert!(!made.exists(), "nothing new, no file");
    save(&mut new(&["a line"]), &made).unwrap();
    assert_eq!(mode(&made), 0o600, "a file it made");

    let there = home.path().join("there");
    std::fs::write(&there, "#V2\n").unwrap();
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o644)).unwrap();
    save(&mut new(&["another"]), &there).unwrap();
    assert_eq!(mode(&there), 0o600, "a file that was there as 0644");
}

/// The file keeps as many lines as a prompt does: past that, the oldest go.
#[test]
fn the_oldest_lines_go_past_what_a_prompt_keeps() {
    let kept = rustyline::Config::default().max_history_size();
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("history");
    let old: Vec<String> = (0..kept).map(|i| format!("old {i}")).collect();
    save(&mut old.clone(), &file).unwrap();
    save(&mut new(&["new 0", "new 1"]), &file).unwrap();
    let lines = saved(&file);
    assert_eq!(lines.len(), kept);
    assert_eq!(lines[..kept - 2], old[2..]);
    assert_eq!(lines[kept - 2..], ["new 0", "new 1"]);
}

/// A file from an older rustyline (no `#V2` line, a line each, nothing
/// escaped) is read as it reads one, and written back in today's form.
#[test]
fn an_older_file_is_read_and_written_back_as_v2() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("history");
    std::fs::write(&file, "first\nC:\\dir\n").unwrap();
    save(&mut new(&["third"]), &file).unwrap();
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("#V2\n"));
    assert_eq!(saved(&file), ["first", r"C:\dir", "third"]);
}

/// A new line equal to the line before it in the file goes in once, as a
/// prompt's history adds it.
#[test]
fn a_line_equal_to_the_one_before_it_goes_in_once() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("history");
    save(&mut new(&["ls"]), &file).unwrap();
    save(&mut new(&["ls", "pwd", "ls"]), &file).unwrap();
    assert_eq!(saved(&file), ["ls", "pwd", "ls"]);
}

/// How many times the race below saves.
const SAVES: usize = 2000;

/// The most dirs the race below makes while it saves.
const MOST_DIRS: usize = 100_000;

/// A dir another thread makes while the history is saved can be used.
/// rustyline's own save set the process's umask to 0177 around making its
/// file, and a dir made in that moment came out 0600: nothing could go in
/// it.
#[test]
fn a_dir_made_while_the_history_is_saved_can_be_used() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("history");
    let dirs = home.path().join("dirs");
    std::fs::create_dir(&dirs).unwrap();
    let saving = AtomicBool::new(true);
    let (made, unusable) = std::thread::scope(|scope| {
        // A dir, then one in it: the second fails in a dir made 0600.
        let maker = scope.spawn(|| {
            let (mut made, mut unusable) = (0, 0);
            while saving.load(Ordering::Relaxed) && made < MOST_DIRS {
                let dir = dirs.join(made.to_string());
                let inside =
                    std::fs::create_dir(&dir).and_then(|()| std::fs::create_dir(dir.join("in")));
                unusable += usize::from(inside.is_err());
                made += 1;
            }
            (made, unusable)
        });
        for i in 0..SAVES {
            save(&mut vec![format!("line {i}")], &file).unwrap();
        }
        saving.store(false, Ordering::Relaxed);
        maker.join().unwrap()
    });
    assert_eq!(unusable, 0, "of {made} dirs made while saving");
}
