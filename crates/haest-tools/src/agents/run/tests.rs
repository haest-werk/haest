//! A subagent's note counts its caps in words that agree with the count.

use super::*;
use haest_core::caps::{TurnCaps, TurnCapsSource};

use crate::agents::{HumanUsd, InstructionFiles, MemberCaps, SubagentParent};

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
        cwd: None,
    };
    let note = subagent_note(&member);
    assert!(note.contains("1 model call,"), "{note}");
    assert!(note.contains("1 minute."), "{note}");
    assert_eq!(wall_clock(Duration::from_secs(1)), "1 second");
}

/// A parent whose human's cap the test sets.
struct Human(std::sync::Mutex<Option<HumanUsd>>);

impl crate::Inbox for Human {
    fn submit(&self, _: String) {}
}

#[async_trait::async_trait]
impl SubagentParent for Human {
    fn deps(&self) -> haest_core::SharedDeps {
        unreachable!()
    }
    fn base_tools(&self) -> haest_core::Tools {
        unreachable!()
    }
    async fn system_prompt(
        &self,
        _: &str,
        _: &[haest_core::ToolRef],
        _: InstructionFiles,
    ) -> String {
        unreachable!()
    }
    fn default_model(&self) -> (String, Option<haest_core::provider::Effort>) {
        unreachable!()
    }
    fn subagent_usd(&self) -> Option<HumanUsd> {
        *self.0.lock().unwrap()
    }
}

/// (temporary cap, its own, the human's lasting one, may exceed, after).
#[test]
fn a_temporary_cap_ends_for_a_running_subagent_too() {
    let lasting = |usd| {
        Some(HumanUsd {
            usd,
            temporary: false,
        })
    };
    for (started, own, after, may_exceed, expected) in [
        (0.0, 0.0, None, false, 0.5),
        (0.0, 0.0, lasting(2.0), true, 2.0),
        (5.0, 5.0, None, true, 0.5),
        (0.0, 3.0, None, false, 0.5),
        (0.0, 3.0, None, true, 3.0),
        (0.0, 3.0, lasting(2.0), true, 2.0),
        (5.0, 0.2, None, false, 0.2),
    ] {
        let temporary = Some(HumanUsd {
            usd: started,
            temporary: true,
        });
        let parent = std::sync::Arc::new(Human(std::sync::Mutex::new(temporary)));
        let caps = ChildCaps {
            caps: TurnCaps::default().into(),
            subagent: MemberCaps::new(own, 1, Duration::ZERO),
            temporary: Some(TemporaryUsd {
                parent: parent.clone().into(),
                started,
                setting: 0.5,
                may_exceed,
            }),
        };
        let usd = || caps.turn_caps("m").unwrap().max_turn_usd;
        assert_eq!(usd(), own, "in force");
        *parent.0.lock().unwrap() = after;
        assert_eq!(usd(), expected, "{started} {own} {after:?} {may_exceed}");
    }
}
