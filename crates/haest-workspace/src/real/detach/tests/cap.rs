//! The watchdog's cut of an output file grown past its cap. How a cut's
//! steps fall among the job's prints, and how it is counted, is the
//! watchdog's own tests' (`job::watchdog::tests`); here, a real job, and
//! how the detach reads the count.

use super::*;

#[tokio::test]
async fn a_job_that_prints_past_the_cap_is_cut_back_and_told_so() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    let small = RealDetach {
        cap: 100_000,
        ..detach()
    };
    // 1 MB at once; the last line once the watchdog has cut the file: its
    // line is in it and the file is down to the cap. The line alone is not
    // enough: it is written over the file's start before the cut, and a
    // line printed in between goes with what is cut.
    let out = files.output().display().to_string();
    let command = format!(
        "head -c 1000000 /dev/zero | tr '\\0' x; \
         until grep -q 'was cut' '{out}' && [ \"$(wc -c < '{out}')\" -le 100000 ]; do sleep 0.1; done; \
         echo last"
    );
    let process = small
        .start(&command, dir.path(), &files, HOUR)
        .await
        .unwrap();
    let job = Started::new(process, files, dir);
    assert_eq!(end_of(&job).await, DetachedState::Exited(0));
    let size = small.size(&job.files).await.unwrap();
    assert!(size < 100_000, "the file was never cut back: {size} bytes");
    let all = small.read(&job.files, 0, 100_000).await.unwrap();
    let all = String::from_utf8(all).unwrap();
    assert!(all.contains("was cut"), "{all:?}");
    assert!(all.ends_with("last\n"), "{all:?}");
    assert_eq!(
        small.cuts(&job.files).await.unwrap(),
        Cuts::Settled(1),
        "one cut, counted done"
    );
}

/// A cut a kill broke off never ends: once the end is written it counts as
/// not done, so no reader waits on it. Before, it reads as under way.
#[tokio::test]
async fn a_cut_a_kill_broke_off_counts_as_not_done() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path().join("job"));
    std::fs::create_dir_all(files.dir()).unwrap();
    std::fs::write(cut_count(&files), "xxx").unwrap();
    assert_eq!(detach().cuts(&files).await.unwrap(), Cuts::UnderWay);
    std::fs::write(files.exit(), "killed\n").unwrap();
    assert_eq!(detach().cuts(&files).await.unwrap(), Cuts::Settled(1));
}
