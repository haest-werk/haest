//! The line history's file, one for every haest, as the line prompt and the
//! pane's composer both save it. It is rustyline's format, so its
//! `FileHistory::load` reads it, but written here: rustyline's own `save`
//! sets the process's umask (to 0177) around making the file, so a dir any
//! other thread made in that moment came out 0600, with nothing able to go
//! in it; and it writes the file over with what this haest holds, losing
//! what another haest saved since this one read it.

use std::{
    fs::{OpenOptions, Permissions},
    io::{BufWriter, Read, Seek, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

/// The first line of rustyline's history file since it could hold a line
/// with a newline in it.
const V2: &str = "#V2";

/// `new`, the lines this haest's history took since it last saved, merged
/// into `file` (its dir made if need be): what the file holds now (another
/// haest may have saved since this one read it), then `new`, a line equal
/// to the one before it not twice, and as many of the newest as a prompt
/// keeps (rustyline's default; neither prompt sets one). It is written as
/// rustyline's `FileHistory::save` writes it, owner-only (0600: made so or
/// set so), and locked from the read to the end of the write. `new` is
/// emptied once it is in the file; with nothing new the file is left alone.
pub(crate) fn save(new: &mut Vec<String>, file: &Path) -> std::io::Result<()> {
    if new.is_empty() {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut out = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(file)?;
    // `mode` is only for a file the open makes.
    out.set_permissions(Permissions::from_mode(0o600))?;
    // Read, merged and written back under one lock (and one descriptor:
    // rustyline's `load` would flock a second one and wait on this lock), so
    // another haest saving meanwhile waits, and its lines stay.
    out.lock()?;
    let mut text = String::new();
    out.read_to_string(&mut text)?;
    let lines = merged(entries(&text), new);
    out.set_len(0)?;
    out.rewind()?;
    let mut write = BufWriter::new(&out);
    writeln!(write, "{V2}")?;
    for line in lines {
        writeln!(write, "{}", line.replace('\\', r"\\").replace('\n', r"\n"))?;
    }
    write.flush()?;
    new.clear();
    Ok(())
}

/// The entries in a history file's `text`, as rustyline's `FileHistory::load`
/// reads them: after a `#V2` line each one unescaped, in an older file
/// (no such line) each line as it is; empty lines skipped.
fn entries(text: &str) -> Vec<String> {
    let mut lines = text.lines().peekable();
    let v2 = lines.next_if_eq(&V2).is_some();
    lines
        .filter(|line| !line.is_empty())
        .map(|line| if v2 { unescaped(line) } else { line.to_owned() })
        .collect()
}

/// A V2 line's entry: `\n` a newline and `\\` a backslash. A line with any
/// other escape is taken as it is, as rustyline takes it.
fn unescaped(line: &str) -> String {
    let mut entry = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            entry.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => entry.push('\n'),
            Some('\\') => entry.push('\\'),
            _ => return line.to_owned(),
        }
    }
    entry
}

/// `lines`, then `new`, a line equal to the one before it not twice (as
/// rustyline's history adds them), the newest a history keeps.
fn merged(mut lines: Vec<String>, new: &[String]) -> Vec<String> {
    for line in new {
        if lines.last() != Some(line) {
            lines.push(line.clone());
        }
    }
    let kept = rustyline::Config::default().max_history_size();
    lines.split_off(lines.len().saturating_sub(kept))
}

#[cfg(test)]
mod tests;
