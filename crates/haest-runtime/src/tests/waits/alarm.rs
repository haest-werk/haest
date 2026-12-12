//! The alarm of a turn that waits goes by the wall clock: a ring before its
//! time (a host's waker that rings early, tokio's clock ahead of the wall
//! clock) arms it again, and the turn goes on once the wall clock gets there.
//! A conversation that ends while it waits disarms its alarm, and what the
//! waker still holds of it never keeps the session locked. No test depends
//! on how much real time passes while it runs: each moves a fake wall clock
//! itself, or waits an hour it never reaches.

use std::{path::Path, sync::Mutex};

use haest_core::{
    ChildEnv, WorkspaceMode, now_ms,
    run::{Alarm, RunKey, Waker},
};

use super::*;
use crate::BuildError;

/// A host's waker that rings every alarm at once, early, and counts arms.
/// At its third arm the wall clock gets to the alarm's time.
#[derive(Clone)]
struct Early(Arc<Mutex<usize>>, FakeWallClock);

impl Waker for Early {
    fn arm(&self, at_ms: u64, alarm: Alarm) {
        let arms = {
            let mut arms = self.0.lock().unwrap();
            *arms += 1;
            *arms
        };
        if arms == 3 {
            self.1.set(at_ms);
        }
        alarm.ring();
    }
    fn disarm(&self, _run: &RunKey) {}
}

#[tokio::test]
async fn a_ring_before_its_time_arms_the_wait_again_until_the_wall_clock_gets_there() {
    let wall = FakeWallClock::install(START_MS);
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({"seconds": 0.3, "reason": "a moment"}))]),
        text_answer("on"),
    ]);
    let early = Early(Arc::default(), wall);
    let inputs = RuntimeInputs::new(durable(), World::files(fs.clone()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver())
        .with_waker(early.clone());
    let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    turn_that_waits(&mut rt).await;
    let until = rt.waiting().and_then(|w| w.until).expect("a time");
    tokio::time::timeout(Duration::from_secs(5), rt.alarm())
        .await
        .expect("it rings once its time comes");
    assert!(now_ms() >= until, "not before its time");
    // The turn's end armed it; each of the two early rings armed it again.
    assert_eq!(*early.0.lock().unwrap(), 3);
    let input = rt.next_agent_turn().expect("the turn goes on");
    let end = rt.run(&input, &mut |_: LoopEvent| {}).await;
    assert_eq!(end.stop_reason, StopReason::EndTurn);
}

#[cfg(feature = "session")]
mod driven {
    use haest_session::{Hub, Input, start};

    use super::*;

    /// tokio's paused clock runs an hour ahead of the wall clock: the turn
    /// still goes on, once the wall clock passes its time.
    #[tokio::test(start_paused = true)]
    async fn over_a_session_a_wait_goes_on_once_the_wall_clock_passes_its_time() {
        let wall = FakeWallClock::install(START_MS);
        let fs = Arc::new(MemFs::new());
        let model = ScriptedProvider::new([
            tool_answer(&[("w1", "Wait", json!({"seconds": 1.5, "reason": "a moment"}))]),
            text_answer("later"),
        ]);
        let rt = built(&fs, durable(), &model, Resume::New).await;
        let session = start(rt, Hub::new("s"));
        let end = session.turn(Input::human("wait a moment")).await.unwrap();
        assert_eq!(end.stop_reason, StopReason::Waiting);
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(model.requests().len(), 1, "not before the wall clock");
        wall.set(START_MS + 1_700);
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(model.requests().len(), 2, "the turn went on");
        session.close().await;
    }
}

/// A host's waker that keeps what it is asked: the alarms armed, the runs
/// disarmed.
#[derive(Clone, Default)]
struct Kept {
    armed: Arc<Mutex<Vec<Alarm>>>,
    disarmed: Arc<Mutex<Vec<RunKey>>>,
}

impl Waker for Kept {
    fn arm(&self, _at_ms: u64, alarm: Alarm) {
        self.armed.lock().unwrap().push(alarm);
    }
    fn disarm(&self, run: &RunKey) {
        self.disarmed.lock().unwrap().push(run.clone());
    }
}

/// A conversation that ends while its turn waits disarms its alarm, once:
/// nothing rings for it after (a host's waker that outlives it, and what the
/// alarm holds, the host's UI with it, are let go of). A restart arms it
/// again from the session file.
#[tokio::test]
async fn a_conversation_that_ends_while_it_waits_disarms_its_alarm_once() {
    for shut_down in [true, false] {
        let fs = Arc::new(MemFs::new());
        let model = waits(json!({"seconds": 3600, "reason": "an hour"}));
        let kept = Kept::default();
        let inputs = RuntimeInputs::new(durable(), World::files(fs.clone()))
            .with_providers(crate::testkit::unnudged())
            .with_models(model.resolver())
            .with_waker(kept.clone());
        let mut rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
            .await
            .unwrap();
        turn_that_waits(&mut rt).await;
        assert_eq!(kept.armed.lock().unwrap().len(), 1);
        if shut_down {
            rt.shut_down().await;
        }
        drop(rt);
        let disarmed = kept.disarmed.lock().unwrap().clone();
        assert_eq!(disarmed.len(), 1, "shut down first: {shut_down}");
    }
}

/// Durable turns on the real disk in `dir`, where a session's lock is a
/// real one.
fn on_disk(dir: &Path) -> Settings {
    Settings {
        durable: true,
        approvals: false,
        workspace: WorkspaceMode::Shut,
        data_dir: dir.join("data"),
        ..Settings::bare(dir, dir)
    }
}

/// A conversation on the real disk in `dir` whose model answers from `model`.
async fn built_on_disk(
    dir: &Path,
    model: &ScriptedProvider,
    resume: Resume,
) -> Result<Runtime<Recorded>, BuildError> {
    let inputs = RuntimeInputs::new(on_disk(dir), World::disk(ChildEnv::default()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let opts = BuildOptions {
        resume,
        ..BuildOptions::default()
    };
    build(inputs, Recorded::default(), Deny, opts).await
}

/// A conversation that ends while its turn waits lets its session go as it
/// is dropped, shut down first or not: another run resumes it at once,
/// before this one's executor runs again (the alarm's timer it stopped
/// included).
#[tokio::test]
async fn a_conversation_that_ends_while_it_waits_lets_its_session_go_at_once() {
    for shut_down in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = std::fs::canonicalize(tmp.path()).unwrap();
        let model = waits(json!({"seconds": 3600, "reason": "an hour"}));
        let mut rt = built_on_disk(&dir, &model, Resume::New).await.unwrap();
        turn_that_waits(&mut rt).await;
        let id = rt.session_id();
        if shut_down {
            rt.shut_down().await;
        }
        drop(rt);
        // On a thread and an executor of its own, while this one waits.
        let resumed = std::thread::scope(|s| {
            let resume = s.spawn(|| {
                let exec = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                let model = ScriptedProvider::new([]);
                exec.block_on(built_on_disk(&dir, &model, Resume::Id(id)))
                    .map(drop)
            });
            resume.join().unwrap()
        });
        assert!(resumed.is_ok(), "shut down first: {shut_down}: {resumed:?}");
    }
}
