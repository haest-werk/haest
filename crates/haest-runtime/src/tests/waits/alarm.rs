//! The alarm of a turn that waits goes by the wall clock: a ring before its
//! time (a host's waker that rings early, tokio's clock ahead of the wall
//! clock) arms it again, and the turn goes on once the wall clock gets there.

use std::sync::Mutex;

use haest_core::{
    now_ms,
    run::{Alarm, RunKey, Waker},
};

use super::*;

/// A host's waker that rings every alarm at once, early, and counts arms.
#[derive(Clone, Default)]
struct Early(Arc<Mutex<usize>>);

impl Waker for Early {
    fn arm(&self, _at_ms: u64, alarm: Alarm) {
        *self.0.lock().unwrap() += 1;
        alarm.ring();
    }
    fn disarm(&self, _run: &RunKey) {}
}

#[tokio::test]
async fn a_ring_before_its_time_arms_the_wait_again_until_the_wall_clock_gets_there() {
    let fs = Arc::new(MemFs::new());
    let model = ScriptedProvider::new([
        tool_answer(&[("w1", "Wait", json!({"seconds": 0.3, "reason": "a moment"}))]),
        text_answer("on"),
    ]);
    let early = Early::default();
    let inputs = RuntimeInputs::new(durable(), World::files(fs.clone()))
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
    assert!(
        *early.0.lock().unwrap() > 1,
        "each early ring armed it again"
    );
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
        std::thread::sleep(Duration::from_millis(1700));
        tokio::time::sleep(Duration::from_secs(120)).await;
        assert_eq!(model.requests().len(), 2, "the turn went on");
        session.close().await;
    }
}
