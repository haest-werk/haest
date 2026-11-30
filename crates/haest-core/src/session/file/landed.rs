//! What the lines a session file's writer appended since the last flush
//! came to: a flush says whether one failed.

use std::io;

/// The first line since the last flush that failed, as its kind and text
/// (an [`io::Error`] is not `Clone`): told to every flush queued before the
/// next line, so each one waiting on it hears.
#[derive(Debug, Default)]
pub(super) struct Landed {
    failed: Option<(io::ErrorKind, String)>,
    flushed: bool,
}

impl Landed {
    /// A line was appended, with `res`; the first after a flush starts over.
    pub(super) fn line(&mut self, res: &io::Result<()>) {
        if std::mem::take(&mut self.flushed) {
            self.failed = None;
        }
        if let Err(e) = res
            && self.failed.is_none()
        {
            self.failed = Some((e.kind(), crate::error::report(e)));
        }
    }

    /// A flush: Ok when every line since the one before landed.
    pub(super) fn flush(&mut self) -> io::Result<()> {
        self.flushed = true;
        match &self.failed {
            Some((kind, why)) => Err(io::Error::new(
                *kind,
                format!("a session record was not written: {why}"),
            )),
            None => Ok(()),
        }
    }
}
