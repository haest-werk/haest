//! A scratch directory a test's commands write to, removed when the test
//! ends, pass or fail.

use std::path::PathBuf;

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    /// An empty directory of its own for the test `name`.
    pub(crate) fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("haest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }

    /// A shell command that appends a line to `file` each time it runs.
    pub(crate) fn mark(&self, file: &str) -> String {
        format!("echo run >> '{}'", self.path(file).display())
    }

    /// How often [`mark`](Self::mark)`(file)` ran.
    pub(crate) fn runs(&self, file: &str) -> usize {
        std::fs::read_to_string(self.path(file)).map_or(0, |s| s.lines().count())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
