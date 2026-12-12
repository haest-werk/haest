//! T57 G2: a durable turn stopped part way, whose end cannot be read back
//! from the session file: whether it ended is unknown, so it is kept for a
//! resume (what that would go on with is let go of, never ended), and the
//! human hears why.

use haest_core::{
    LoopEvent, StopReason,
    testing::{ScriptedProvider, error_answer},
};

use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
    tests::{rewind::faulty::Faulty, waits},
};

/// The human stops a durable turn as its model call fails; as its end is
/// read back, the disk refuses the read, or does not. Refused: the turn is
/// kept open and a warning says why. Read: it ended, and nothing is said.
/// Either way the human's stop is no suspend (round 2 N9): what arrives
/// next still runs on its own.
#[tokio::test]
async fn a_stopped_turn_whose_end_cannot_be_read_is_kept_and_said() {
    for refused in [true, false] {
        let disk = Faulty::new();
        let model = ScriptedProvider::new([error_answer("the stream broke")]);
        let inputs = RuntimeInputs::new(waits::durable(), World::files(disk.clone()))
            .with_providers(crate::testkit::unnudged())
            .with_models(model.resolver());
        let built = build(inputs, Recorded::default(), Deny, BuildOptions::default());
        let mut rt = built.await.unwrap();
        let control = rt.agent().control();
        let refuses = disk.clone();
        let mut sink = move |ev: LoopEvent| match ev {
            LoopEvent::ModelStart { .. } => control.abort(),
            LoopEvent::TurnEnd { .. } if refused => refuses.refuse_next_read(),
            _ => {}
        };
        let before = rt.ui().warnings().len();
        let end = rt.human_turn("go", &mut sink).await;
        assert_eq!(end.stop_reason, StopReason::Aborted, "{end:?}");
        let warned = rt.ui().warnings().len() > before;
        assert_eq!(
            (rt.turn_open(), warned),
            (refused, refused),
            "refused {refused}"
        );
        assert!(!rt.turn_suspended(), "refused {refused}");
    }
}
