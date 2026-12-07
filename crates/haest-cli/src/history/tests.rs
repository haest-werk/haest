use std::{
    os::unix::fs::PermissionsExt,
    sync::atomic::{AtomicBool, Ordering},
};

use super::*;

/// The mode of `file`, its permission bits only.
fn mode(file: &Path) -> u32 {
    std::fs::metadata(file).unwrap().permissions().mode() & 0o777
}

/// What is saved loads back as it was, through rustyline's own reader (the
/// line prompt's and the composer's): backslashes, newlines and any
/// character.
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
    let mut history = FileHistory::new();
    for entry in entries {
        history.add(entry).unwrap();
    }
    save(&history, &file).unwrap();
    let mut loaded = FileHistory::new();
    loaded.load(&file).unwrap();
    assert_eq!(loaded.iter().collect::<Vec<_>>(), entries);
}

/// The file is its owner's alone, made so or already there for anyone to
/// read; its dir is made if need be.
#[test]
fn the_file_is_its_owners_alone() {
    let home = tempfile::tempdir().unwrap();
    let mut history = FileHistory::new();
    history.add("a line").unwrap();
    let made = home.path().join("data/history");
    save(&history, &made).unwrap();
    assert_eq!(mode(&made), 0o600, "a file it made");

    let there = home.path().join("there");
    std::fs::write(&there, "#V2\n").unwrap();
    std::fs::set_permissions(&there, std::fs::Permissions::from_mode(0o644)).unwrap();
    history.add("another").unwrap();
    save(&history, &there).unwrap();
    assert_eq!(mode(&there), 0o600, "a file that was there as 0644");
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
        let mut history = FileHistory::new();
        for i in 0..SAVES {
            history.add(&format!("line {i}")).unwrap();
            save(&history, &file).unwrap();
        }
        saving.store(false, Ordering::Relaxed);
        maker.join().unwrap()
    });
    assert_eq!(unusable, 0, "of {made} dirs made while saving");
}
