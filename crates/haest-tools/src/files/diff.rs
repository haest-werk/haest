//! What Write and Edit changed, for a host's transcript ([`envelope`]): a
//! unified diff numbered by the file's own lines. The model never reads it.

use std::{path::Path, time::Duration};

use haest_core::fs::Fs;
use serde_json::{Value, json};
use similar::TextDiff;

/// Lines of context around each change, as `diff -u` keeps.
const CONTEXT: usize = 3;

/// A longer diff is not carried: a host draws the start of it, and every
/// result goes through the session's stream.
const MAX_DIFF_BYTES: usize = 64 * 1024;

/// Past this the diff is approximated (similar's deadline): replacing a
/// word on every line of a large file would otherwise take Myers' worst
/// case.
const DIFF_TIME: Duration = Duration::from_millis(100);

/// A file Write replaces is read for its diff only up to this size: a
/// bigger one would make a diff over [`MAX_DIFF_BYTES`] unless almost
/// nothing changed.
const MAX_BEFORE_BYTES: u64 = 1 << 20;

/// The result envelope `{"kind": "diff", "path", "diff"}`: `before` to
/// `after` of the file at `path`, as unified diff hunks with no `---`/`+++`
/// header (the path is its own field). None when the diff is over
/// [`MAX_DIFF_BYTES`].
pub(super) fn envelope(path: &Path, before: &str, after: &str) -> Option<Value> {
    let diff = TextDiff::configure()
        .timeout(DIFF_TIME)
        .diff_lines(before, after)
        .unified_diff()
        .context_radius(CONTEXT)
        .to_string();
    (diff.len() <= MAX_DIFF_BYTES)
        .then(|| json!({"kind": "diff", "path": path.display().to_string(), "diff": diff}))
}

/// The text Write is about to replace at `path`, for its diff: empty for a
/// new file, None for one too big, not text, or unreadable (the write goes
/// on, with no diff).
pub(super) async fn before_write(fs: &dyn Fs, path: &Path) -> Option<String> {
    if !fs.exists(path).await {
        return Some(String::new());
    }
    let stat = fs.stat(path).await.ok()?;
    if stat.is_dir() || stat.size > MAX_BEFORE_BYTES {
        return None;
    }
    fs.read_to_string(path).await.ok()
}
