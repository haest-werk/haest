//! A scratch directory a test's commands write to, removed when the test
//! ends, pass or fail (a [`TempDir`]).

use std::path::PathBuf;

use tempfile::TempDir;

pub(crate) struct Scratch(TempDir);

impl Scratch {
    /// An empty directory of its own for the test `name`.
    pub(crate) fn new(name: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix(&format!("haest-{name}-"))
            .tempdir()
            .expect("the temp dir is writable");
        Self(dir)
    }

    pub(crate) fn path(&self, file: &str) -> PathBuf {
        self.0.path().join(file)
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
