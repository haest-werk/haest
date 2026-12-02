//! `haest ctl logs`: a background session's log, what its terminal would
//! have shown and why it stopped, while it runs and once it has ended. The
//! model's text went into the file byte for byte, so it is shown [`inert`]:
//! nothing in it can act on this terminal.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use haest::transport::connect_session;

use crate::{daemon::log_dir, render::inert};

/// How often a followed log is read again.
const POLL: Duration = Duration::from_millis(200);

/// How many reads go by between two looks whether the session still runs.
const ALIVE_EVERY: u32 = 10;

/// Background session `id`'s log (an id, or a prefix only one log's has),
/// from `data_dir`; with `follow`, what it writes after, until it ends,
/// whose socket is in `dir`.
pub(super) async fn show(
    dir: &Path,
    data_dir: &Path,
    id: &str,
    follow: bool,
) -> Result<(), String> {
    let (sid, path) = find(&log_dir(data_dir), id)?;
    let mut file = File::open(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut held = Vec::new();
    let mut reads = 0;
    loop {
        let more =
            read_more(&mut file, &mut held).map_err(|e| format!("{}: {e}", path.display()))?;
        print_lines(&mut held, !follow);
        if !follow {
            return Ok(());
        }
        reads += 1;
        if more == 0 && reads % ALIVE_EVERY == 0 && connect_session(dir, &sid).await.is_err() {
            print_lines(&mut held, true);
            return Ok(());
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The one log in `dir` whose session id is `id` or starts with it.
fn find(dir: &Path, id: &str) -> Result<(String, PathBuf), String> {
    let none = || {
        format!(
            "no background session's log starts with {id} (haest ctl list lists the ones running)"
        )
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Err(none());
    };
    let mut found = entries.filter_map(|e| {
        let path = e.ok()?.path();
        let sid = path
            .file_name()?
            .to_str()?
            .strip_suffix(".log")?
            .to_string();
        sid.starts_with(id).then_some((sid, path))
    });
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(none()),
        (Some(_), Some(_)) => Err(format!(
            "more than one background session's log starts with {id}: give more of it"
        )),
    }
}

/// What the file holds past what was read, onto `held`; how many bytes.
fn read_more(file: &mut File, held: &mut Vec<u8>) -> std::io::Result<usize> {
    let at = file.stream_position()?;
    let end = file.seek(SeekFrom::End(0))?;
    file.seek(SeekFrom::Start(at))?;
    if end <= at {
        return Ok(0);
    }
    file.read_to_end(held)
}

/// The whole lines in `held` on stdout, inert; with `all`, the rest too.
fn print_lines(held: &mut Vec<u8>, all: bool) {
    let cut = if all {
        held.len()
    } else {
        held.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
    };
    if cut == 0 {
        return;
    }
    let lines: Vec<u8> = held.drain(..cut).collect();
    let text = String::from_utf8_lossy(&lines);
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(inert(&text).as_bytes());
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_is_found_by_a_prefix_only_it_has() {
        let dir = std::env::temp_dir().join(format!("hc-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for sid in ["abc111", "abc222", "def333"] {
            std::fs::write(dir.join(format!("{sid}.log")), "x").unwrap();
        }
        assert_eq!(find(&dir, "def").unwrap().0, "def333");
        assert_eq!(find(&dir, "abc2").unwrap().0, "abc222");
        assert!(find(&dir, "abc").is_err(), "two start with it");
        assert!(find(&dir, "zzz").is_err());
        assert!(find(&dir.join("none"), "a").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
