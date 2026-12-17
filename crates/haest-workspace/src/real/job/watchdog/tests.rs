//! The watchdog's lease and cut, step by step, on files in a temp dir: no
//! clock, no process. The tests take the steps a look takes, in the order
//! it takes them, with the job's prints between them where a real job's
//! could land.

use std::ffi::OsString;

use super::*;

/// A job of cap `cap` whose files are in `dir`.
fn job(dir: &Path, cap: u64) -> Job {
    Job {
        exit: dir.join("exit"),
        lease: dir.join("lease"),
        lease_looks: 100,
        command: OsString::from("true"),
        output: dir.join("output"),
        cap,
        cuts: dir.join("cuts"),
        lock_tries: 0,
        bash: "/bin/bash".into(),
    }
}

/// The watch of `job`, stopped or not.
fn watch(job: &Job, stopped: bool) -> Watch {
    Watch::new(job, Arc::new(AtomicBool::new(stopped))).unwrap()
}

/// What the job prints: appended, as its writer appends.
fn print(job: &Job, text: &str) {
    let mut out = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&job.output)
        .unwrap();
    out.write_all(text.as_bytes()).unwrap();
}

fn text(job: &Job) -> String {
    fs::read_to_string(&job.output).unwrap()
}

/// The ported shape of the bash watchdog's lease: renewed before three
/// looks it runs on; left alone, the second look that reads the same is
/// its last (a lease of two looks).
#[test]
fn a_lease_nobody_renews_runs_out_at_its_last_look() {
    let mut lease = Lease::new(2);
    for renewal in ["1", "2", "3"] {
        assert!(!lease.look(renewal.to_string()), "renewed, it ran out");
    }
    assert!(!lease.look("3".to_string()), "one look the same is not two");
    assert!(lease.look("3".to_string()), "two looks the same");
}

/// A lease file that is not there reads as nothing, the same at every
/// look: a job whose files are gone ends once its lease's time is over.
#[test]
fn a_lease_file_that_is_gone_counts_as_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mut lease = Lease::new(2);
    let gone = dir.path().join("gone");
    assert!(!lease.look(read_lease(&gone)));
    assert!(lease.look(read_lease(&gone)));
}

#[test]
fn a_lease_look_reads_the_first_line_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lease");
    fs::write(&path, "  1765900000000  \nmore\n").unwrap();
    assert_eq!(read_lease(&path), "1765900000000");
}

/// What a job prints while the watchdog cuts its file never lands before
/// the line that says what went: the model would read it as printed after
/// that cut. One print between the cut's two steps, one after.
#[test]
fn what_a_job_prints_during_its_cut_never_lands_before_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    print(&job, &"x".repeat(2000));
    let note = note(job.cap);
    let file = watch(&job, false).out;
    assert!(note_over_start(&file, &note));
    // A reader that sees the file shrink and starts over never reads old
    // output first: the line is in place before the file is cut back.
    assert!(text(&job).starts_with("[haest:"));
    print(&job, "during-1\n");
    cut_to_note(&file, &note);
    print(&job, "during-2\n");
    let all = text(&job);
    assert_eq!(
        all,
        format!("{}during-2\n", String::from_utf8(note).unwrap()),
        "the line, then what the job printed after the cut"
    );
}

/// The count: a byte as the cut begins, one once it is done.
#[test]
fn a_cut_is_counted_as_it_begins_and_once_it_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    print(&job, &"x".repeat(2000));
    assert_eq!(watch(&job, false).cut(), Cut::Done);
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "xx");
    assert!(text(&job).starts_with("[haest:"));
    assert_eq!(
        fs::metadata(&job.output).unwrap().len(),
        note(1000).len() as u64
    );
}

/// A look cuts a file grown past its cap, counts the cut done and lets
/// the lock go; a file at its cap is left alone.
#[test]
fn a_look_cuts_a_file_past_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    let mut w = watch(&job, false);
    print(&job, &"x".repeat(1000));
    assert!(!w.look());
    assert!(!job.cuts.exists(), "a file at its cap was cut");
    print(&job, "x");
    assert!(!w.look());
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "xx");
    assert!(text(&job).starts_with("[haest:"));
    assert!(!job.lock().exists(), "the lock is still held");
}

/// A count byte the disk has no room for (here the count is a link into a
/// dir that is not there): without the first no cut begins, and the file
/// is as it was.
#[test]
fn a_cut_whose_first_count_byte_finds_no_room_does_not_begin() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    print(&job, &"x".repeat(2000));
    std::os::unix::fs::symlink(dir.path().join("nowhere/cuts"), &job.cuts).unwrap();
    assert!(!watch(&job, false).look());
    assert_eq!(
        fs::metadata(&job.output).unwrap().len(),
        2000,
        "a cut began"
    );
    assert!(!job.lock().exists(), "the lock is still held");
}

/// Without a cut's last count byte, the lock stays held (no later cut
/// begins) and the count reads under way until a look adds it.
#[test]
fn a_cut_whose_last_count_byte_found_no_room_is_counted_at_a_later_look() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    let mut w = watch(&job, false);
    // Where a cut left it: its first byte in, the lock held, the last owed.
    fs::create_dir(job.lock()).unwrap();
    w.open = true;
    std::os::unix::fs::symlink(dir.path().join("nowhere/cuts"), &job.cuts).unwrap();
    print(&job, &"x".repeat(2000));
    assert!(!w.look());
    assert!(
        w.open && job.lock().exists(),
        "no room, yet the cut is over"
    );
    fs::remove_file(&job.cuts).unwrap();
    fs::write(&job.cuts, "x").unwrap();
    assert!(!w.look());
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "xx");
    assert!(!w.open && !job.lock().exists());
    assert_eq!(
        fs::metadata(&job.output).unwrap().len(),
        2000,
        "the look that counted the cut also began one"
    );
}

/// A look whose lease ran out says so, before anything else.
#[test]
fn a_look_says_when_the_lease_ran_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = job(dir.path(), 1000);
    job.lease_looks = 1;
    let mut w = watch(&job, false);
    fs::write(&job.lease, "1").unwrap();
    assert!(!w.look());
    assert!(w.look(), "two looks read the same lease");
}

/// A cut that finds the end has the job (the watchdog is stopped) begins
/// nothing: once the end is written, the count no longer moves.
#[test]
fn a_stopped_watchdog_begins_no_cut() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    print(&job, &"x".repeat(2000));
    assert_eq!(watch(&job, true).cut(), Cut::NotBegun);
    assert!(!job.cuts.exists(), "a count byte was added");
    assert_eq!(fs::metadata(&job.output).unwrap().len(), 2000);
}

/// An output file whose name is gone (unlinked, or another file renamed
/// over it) is still the job's, which still writes to it: the watch holds
/// it open, and cuts it past its cap.
#[test]
fn a_look_cuts_the_jobs_file_past_its_cap_once_its_name_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let job = job(dir.path(), 1000);
    let mut w = watch(&job, false);
    let mut writer = OpenOptions::new().append(true).open(&job.output).unwrap();
    fs::remove_file(&job.output).unwrap();
    writer.write_all("x".repeat(2000).as_bytes()).unwrap();
    assert!(!w.look());
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "xx", "no cut");
    assert_eq!(w.out.metadata().unwrap().len(), note(1000).len() as u64);
}

/// Once the end stopped it, a look does nothing: it neither ends the job
/// (its end is written) nor adds a count byte a cut still owes (the count
/// is settled).
#[test]
fn a_stopped_watch_neither_expires_nor_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = job(dir.path(), 1000);
    job.lease_looks = 1;
    let stopped = Arc::new(AtomicBool::new(false));
    let mut w = Watch::new(&job, stopped.clone()).unwrap();
    fs::write(&job.lease, "1").unwrap();
    assert!(!w.look());
    fs::write(&job.cuts, "x").unwrap();
    fs::create_dir(job.lock()).unwrap();
    w.open = true;
    stopped.store(true, Ordering::SeqCst);
    assert!(!w.look(), "a stopped watch's lease ran out");
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "x", "a count byte");
}

/// The end waits for a cut under way: it writes the job's end only once
/// the cut is done and has let go of the lock, and the count then reads
/// done. The test steps the cut and the end's tries at the lock in turn.
#[test]
fn the_end_waits_for_a_cut_under_way() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = job(dir.path(), 1000);
    job.lock_tries = u32::MAX;
    print(&job, &"x".repeat(2000));
    let stopped = Arc::new(AtomicBool::new(false));
    let w = Watch::new(&job, stopped.clone()).unwrap();
    fs::create_dir(job.lock()).unwrap();
    assert!(w.begin());
    cut_file(&w.out, &w.note);
    let (waiting, at_the_lock) = std::sync::mpsc::channel();
    let (go, gone_on) = std::sync::mpsc::channel::<()>();
    let end = std::thread::spawn({
        let job = job.clone();
        move || {
            let watchdog = Watchdog::of(stopped);
            end::finish(&job, "0", &watchdog, || {
                let _ = waiting.send(());
                let _ = gone_on.recv();
            })
        }
    });
    at_the_lock.recv().unwrap();
    assert!(!job.exit.exists(), "the end was written during the cut");
    assert_eq!(w.close(), Cut::Done);
    fs::remove_dir(job.lock()).unwrap();
    drop(go);
    assert!(end.join().unwrap(), "the end did not take the lock");
    assert_eq!(fs::read_to_string(&job.exit).unwrap(), "0\n");
    assert_eq!(fs::read_to_string(&job.cuts).unwrap(), "xx");
    assert!(!job.lock().exists(), "the end kept the lock");
}

/// A cut that holds the lock past the end's tries does not hold the end:
/// the end is written, the lock let go, and the cut, once its file is cut,
/// adds no count byte. The count reads not done ([`Detach::cuts`] of an
/// ended job).
///
/// [`Detach::cuts`]: haest_core::workspace::Detach::cuts
#[test]
fn a_cut_past_the_ends_tries_does_not_hold_the_end_and_counts_nothing_after() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = job(dir.path(), 1000);
    job.lock_tries = 2;
    print(&job, &"x".repeat(2000));
    let stopped = Arc::new(AtomicBool::new(false));
    let w = Watch::new(&job, stopped.clone()).unwrap();
    fs::create_dir(job.lock()).unwrap();
    assert!(w.begin());
    let took = end::finish(&job, "0", &Watchdog::of(stopped), || {});
    assert!(!took);
    assert_eq!(fs::read_to_string(&job.exit).unwrap(), "0\n");
    assert!(!job.lock().exists(), "the end kept the cut's lock");
    cut_file(&w.out, &w.note);
    assert_eq!(w.close(), Cut::Done);
    assert_eq!(
        fs::read_to_string(&job.cuts).unwrap(),
        "x",
        "counted after the end"
    );
}
