//! What the model has not read of a durable run's job file ([`Unread`]),
//! the workspace's count of cuts it is read at ([`settled_cuts`]), and an
//! ended job's file cut down to it ([`kept`]).

use std::time::Duration;

use haest_core::{
    __private::counted,
    run::Recorder,
    workspace::{Cuts, DetachRef, JobFiles},
};
use tokio_util::sync::CancellationToken;

use super::{JobRecord, POLL, whole_chars};
use crate::jobs::{
    MAX_BUFFER,
    entry::{Detached, Leftover},
};

/// The longest a resume waits out a cut of a job's file under way.
pub(super) const CUT_WAIT: Duration = Duration::from_secs(5);

/// What the model has not read of a job's output file, as far as the
/// buffer holds it.
pub(super) struct Unread {
    /// Whole characters, decoded.
    pub(super) text: String,
    /// Bytes before it the buffer could not hold.
    pub(super) missed: usize,
    /// Where the file was read to.
    pub(super) offset: u64,
    /// A character cut off at the end, waiting for its next bytes.
    pub(super) pending: Vec<u8>,
    /// Where the model had read the file to (0 when it was cut back since).
    pub(super) from: u64,
    /// The workspace's count of cuts these offsets are of.
    pub(super) cuts: u64,
}

impl Unread {
    /// What follows `upto` in the job's file, read at the workspace's
    /// `cuts`th cut of it. A file cut back past its cap since (its count
    /// moved) is all unread, however far it has grown again. Only a job
    /// that is `running` still cuts its file: its cut under way is waited
    /// out, and one that came during the read is looked for after it. Any
    /// other's file stands: a cut it left under way (its process gone
    /// mid-cut, with no word of its end) never ends, so it is not waited on.
    pub(super) async fn load(
        detach: &DetachRef,
        files: &JobFiles,
        upto: u64,
        cuts: u64,
        running: bool,
    ) -> Self {
        let settled = settled_cuts(detach, files, cuts, running).await;
        let now = settled.unwrap_or(cuts);
        let upto = if now == cuts { upto } else { 0 };
        let unread = Self::read(detach, files, upto, now).await;
        // A cut still under way after the wait is not waited on again.
        if !running || settled.is_none() {
            return unread;
        }
        // A cut that came during the read moved the bytes under it: the
        // cut file is read from its start.
        match settled_cuts(detach, files, now, true).await {
            Some(after) if after != now => Self::read(detach, files, 0, after).await,
            _ => unread,
        }
    }

    /// What follows `upto` in the job's file, at its `cuts`th cut: the last
    /// [`MAX_BUFFER`] bytes of it at most, from a character's start. A file
    /// shorter than `upto` was cut back since (by a workspace that does not
    /// count its cuts): all of it is unread.
    async fn read(detach: &DetachRef, files: &JobFiles, upto: u64, cuts: u64) -> Self {
        let size = detach.size(files).await.unwrap_or(0);
        let upto = if upto > size { 0 } else { upto };
        let start = upto.max(size.saturating_sub(MAX_BUFFER as u64));
        let len = usize::try_from(size.saturating_sub(start)).unwrap_or(MAX_BUFFER);
        let bytes = detach.read(files, start, len).await.unwrap_or_default();
        // A cut into the middle of a character drops its tail too.
        let lead = if start > upto {
            bytes
                .iter()
                .take(3)
                .take_while(|b| **b & 0xC0 == 0x80)
                .count()
        } else {
            0
        };
        let mut pending = bytes[lead..].to_vec();
        let text = whole_chars(&mut pending);
        Self {
            text,
            missed: usize::try_from(start - upto).unwrap_or(usize::MAX) + lead,
            offset: start + bytes.len() as u64,
            pending,
            from: upto,
            cuts,
        }
    }

    /// Whether there is any: text, or bytes it could not hold.
    pub(super) fn any(&self) -> bool {
        !self.text.is_empty() || !self.pending.is_empty() || self.missed > 0
    }

    /// All of it: the job has ended, so a character cut off stays so.
    pub(super) fn all(self) -> String {
        let mut text = self.text;
        text.push_str(&String::from_utf8_lossy(&self.pending));
        text
    }
}

/// How many times the workspace has cut `files`' output; None while a cut
/// is under way. A cut takes a moment: `wait` waits one out, looking every
/// [`POLL`], for [`CUT_WAIT`] at most (a resume, which has no next look),
/// and None still means it never ended (its workspace stalled). `held` (the
/// count the reader's offset is of) when the count cannot be read: the size
/// still shows a cut that left the file shorter than the offset.
pub(super) async fn settled_cuts(
    detach: &DetachRef,
    files: &JobFiles,
    held: u64,
    wait: bool,
) -> Option<u64> {
    let deadline = tokio::time::Instant::now() + CUT_WAIT;
    loop {
        match detach.cuts(files).await {
            Ok(Cuts::Settled(cuts)) => return Some(cuts),
            Ok(Cuts::UnderWay) if wait && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(POLL).await;
            }
            Ok(Cuts::UnderWay) => return None,
            _ => return Some(held),
        }
    }
}

/// How much of an ended job's file is kept at most: a buffer's worth,
/// less room for the line that says what went.
pub(super) const KEPT: u64 = MAX_BUFFER as u64 - 256;

/// An ended job's output file, which the model has read to `read_to` (an
/// offset at the workspace's `cuts`th cut of it), cut down to what it has
/// not read, the last [`KEPT`] bytes of it at most, once it holds more than
/// [`MAX_BUFFER`]: a kept file holds no more than the buffer the notice
/// draws its tail from. A
/// line at its start says how much went unread. The model's read is
/// recorded as starting over first, so a stop before the cut shows the
/// file's end again, never less than it had not read. Returns the file's
/// new size; None when nothing was cut.
pub(super) async fn keep_last(
    detach: &DetachRef,
    files: &JobFiles,
    recorder: &Recorder,
    read_to: u64,
    cuts: u64,
) -> Option<u64> {
    let size = detach.size(files).await.ok()?;
    if size <= MAX_BUFFER as u64 || read_to >= size {
        return None;
    }
    let mut from = read_to.max(size - KEPT);
    if from > read_to {
        // A cut into the middle of a character drops its tail too.
        let next = detach.read(files, from, 3).await.ok()?;
        from += next.iter().take_while(|b| **b & 0xC0 == 0x80).count() as u64;
    }
    let missed = from - read_to;
    let head = if missed > 0 {
        let missed = counted(missed, "byte");
        format!(
            "[haest: what this job printed before this line ({missed}) was cut once it ended]\n"
        )
    } else {
        String::new()
    };
    let read = |upto| JobRecord::Read { upto, cuts };
    recorder.record(&read(0)).await.ok()?;
    match detach.cut(files, from, head.as_bytes()).await {
        Ok(size) => Some(size),
        Err(_) => {
            // Nothing cut: the read stands where it stood.
            let _ = recorder.record(&read(read_to)).await;
            None
        }
    }
}

/// What the hub keeps of an ended job taken on with `unread`: its files
/// while the model has output of it to read (cut down to that,
/// [`keep_last`]); else none, and they are removed.
pub(super) async fn kept(
    detach: &DetachRef,
    files: &JobFiles,
    recorder: &Recorder,
    unread: &Unread,
) -> Detached {
    let (mut file_end, mut read_to) = (unread.offset, unread.from);
    let leftover = if unread.any() {
        if let Some(size) = keep_last(detach, files, recorder, read_to, unread.cuts).await {
            (file_end, read_to) = (size, 0);
        }
        Some(Leftover {
            detach: detach.clone(),
            files: files.clone(),
        })
    } else {
        let _ = detach.remove(files).await;
        None
    };
    Detached {
        recorder: recorder.clone(),
        file_end,
        read_to,
        cuts: unread.cuts,
        release: CancellationToken::new(),
        leftover,
    }
}
