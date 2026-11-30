//! A disk that fills up mid-session, then has room again: an append that
//! failed costs the record that failed, and no record after it, and the
//! flush after it says so.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use super::*;
use crate::run::{Recorder, ReplayedRun, RunKey, RunStore, RunStoreRef};

/// `store`, and how many queued writes have failed so far.
fn counting_store(fs: &Arc<ModeFs>) -> (JsonlSessionFile, Arc<AtomicUsize>) {
    let failed = Arc::new(AtomicUsize::new(0));
    let count = failed.clone();
    let s = JsonlSessionFile::new_with_error_handler(fs.clone(), DATA, "abc", move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    (s.unwrap(), failed)
}

/// A disk that fills up mid-record keeps what fit of it, and the append
/// fails. The first record written once the disk has room again is a line
/// of its own, so it replays: only the record whose failure was reported is
/// lost.
#[tokio::test]
async fn a_record_written_after_a_failed_append_replays() {
    let fs = Arc::new(ModeFs::default());
    let (s, failed) = counting_store(&fs);
    s.create("c1", Path::new("/x"), 0).await.unwrap();
    s.append(&msg(0, "kept"));
    s.flush().await.unwrap();
    *fs.short_append.lock().unwrap() = Some(20);
    s.append(&msg(1, "cut short"));
    s.append(&msg(2, "go on"));
    assert!(
        s.flush().await.is_err(),
        "a record since the last flush failed"
    );
    assert_eq!(failed.load(Ordering::SeqCst), 1);

    let back = store(&fs).load().await.unwrap();
    assert_eq!(texts(&back.messages), ["kept", "go on"]);
    assert_eq!(back.corrupt_lines, 1, "the record that failed");
}

/// A disk that refuses a write whole keeps nothing of the record: the next
/// one replays, and nothing else is counted lost.
#[tokio::test]
async fn a_record_written_after_an_append_that_wrote_nothing_replays() {
    let fs = Arc::new(ModeFs::default());
    let (s, failed) = counting_store(&fs);
    s.create("c1", Path::new("/x"), 0).await.unwrap();
    s.append(&msg(0, "kept"));
    s.flush().await.unwrap();
    *fs.short_append.lock().unwrap() = Some(0);
    s.append(&msg(1, "refused"));
    s.append(&msg(2, "go on"));
    assert!(
        s.flush().await.is_err(),
        "a record since the last flush failed"
    );
    assert_eq!(failed.load(Ordering::SeqCst), 1);

    let back = store(&fs).load().await.unwrap();
    assert_eq!(texts(&back.messages), ["kept", "go on"]);
    assert_eq!(back.corrupt_lines, 0);
}

/// Every flush that waited on a record that failed hears it; one after
/// the records written once the disk had room again does not.
#[tokio::test]
async fn every_flush_waiting_on_a_failed_record_hears_it_and_no_later_one() {
    let fs = Arc::new(ModeFs::default());
    let s = store(&fs);
    s.create("c1", Path::new("/x"), 0).await.unwrap();
    *fs.short_append.lock().unwrap() = Some(0);
    s.append(&msg(0, "refused"));
    let (first, second) = tokio::join!(s.flush(), s.flush());
    assert!(first.is_err() && second.is_err(), "{first:?} {second:?}");
    s.append(&msg(1, "kept"));
    s.flush().await.unwrap();
}

/// A run store over the session file's own writer, as haest-durable's is.
struct FileStore(Arc<JsonlSessionFile>);

#[async_trait]
impl RunStore for FileStore {
    fn sink(&self, _: &RunKey) -> SessionSinkRef {
        self.0.clone().into()
    }
    async fn load(&self, _: &RunKey) -> io::Result<Option<ReplayedRun>> {
        Ok(None)
    }
}

/// A tool's record that did not land is not Ok: the tool then does not do
/// what it was about to.
#[tokio::test]
async fn a_record_that_did_not_land_is_an_error() {
    let fs = Arc::new(ModeFs::default());
    let file = Arc::new(store(&fs));
    file.create("c", Path::new("/p"), 0).await.unwrap();
    *fs.short_append.lock().unwrap() = Some(0);
    let store = RunStoreRef::new(FileStore(file.clone()));
    let recorder = Recorder::for_call(&store, &RunKey::new("job"), "call-1");
    let wrote = recorder
        .record(&json!({"about": "to send the payment"}))
        .await;
    assert!(
        matches!(wrote, Err(crate::run::RecordError::Write(_))),
        "{wrote:?}"
    );
    recorder
        .record(&json!({"about": "to try again"}))
        .await
        .unwrap();
}
