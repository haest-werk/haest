//! The line history's file, as the line prompt and the pane's composer both
//! save it. It is rustyline's format, so its `FileHistory::load` reads it,
//! but written here: rustyline's own `save` sets the process's umask (to
//! 0177) around making the file, and a dir any other thread made in that
//! moment came out 0600, with nothing able to go in it.

use std::{
    fs::{OpenOptions, Permissions},
    io::{BufWriter, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

use rustyline::history::{FileHistory, History};

/// `history` into `file` (its dir made if need be), as rustyline's
/// `FileHistory::save` writes it: a `#V2` line, then each entry on a line of
/// its own, a backslash in it as `\\` and a newline as `\n`. The file is its
/// owner's alone (0600), made so or set so, and locked while it is written.
/// An empty history leaves the file as it is, as rustyline's save does.
pub(crate) fn save(history: &FileHistory, file: &Path) -> std::io::Result<()> {
    if history.is_empty() {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(file)?;
    // `mode` is only for a file the open makes.
    out.set_permissions(Permissions::from_mode(0o600))?;
    // Emptied once locked: another haest saving the same file meanwhile
    // finishes first.
    out.lock()?;
    out.set_len(0)?;
    let mut lines = BufWriter::new(&out);
    lines.write_all(b"#V2\n")?;
    for entry in history.iter() {
        let entry = entry.replace('\\', r"\\").replace('\n', r"\n");
        writeln!(lines, "{entry}")?;
    }
    lines.flush()
}

#[cfg(test)]
mod tests;
