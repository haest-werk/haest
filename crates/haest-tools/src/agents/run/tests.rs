//! A subagent's note counts its caps in words that agree with the count.

use super::*;
use crate::agents::MemberCaps;

/// A member capped at one model call and a minute is told "1 model call"
/// and "1 minute", not "1 model calls" and "1 minutes".
#[test]
fn a_cap_of_one_reads_in_the_singular() {
    let member = MemberStart {
        name: "scout".into(),
        id: "scout-1".into(),
        parent: "main".into(),
        depth: 1,
        input: SpawnInput::default(),
        model_spec: "fake:m1".into(),
        caps: MemberCaps::new(1.0, 1, Duration::from_secs(60)),
    };
    let note = subagent_note(&member);
    assert!(note.contains("1 model call,"), "{note}");
    assert!(note.contains("1 minute."), "{note}");
    assert_eq!(wall_clock(Duration::from_secs(1)), "1 second");
}
