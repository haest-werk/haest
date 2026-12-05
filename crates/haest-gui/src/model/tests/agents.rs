//! The subagent tree.

use super::*;

#[test]
fn subagents_build_a_tree_from_their_parents_names() {
    let mut s = session();
    let started = |name: &str, parent: &str| Outbound::SubagentStarted {
        name: name.into(),
        parent: parent.into(),
        description: format!("{name}'s job"),
    };
    s.apply(&frame(
        1,
        10,
        Path::subagent("a1"),
        started("reader", "main"),
    ));
    s.apply(&frame(
        2,
        20,
        Path::subagent("b2"),
        started("digger", "reader"),
    ));
    s.apply(&frame(3, 30, Path::subagent("b2"), model_start()));
    assert!(s.tree.get("b2").unwrap().streaming);
    s.apply(&frame(
        4,
        40,
        Path::subagent("b2"),
        LoopEvent::TextDelta {
            text: "found".into(),
        },
    ));
    s.apply(&frame(
        5,
        50,
        Path::subagent("b2"),
        Outbound::SubagentStopped { ok: false },
    ));
    s.apply(&frame(
        6,
        60,
        Path::subagent("a1"),
        Outbound::SubagentStopped { ok: true },
    ));

    let flat: Vec<_> = s
        .tree
        .flatten()
        .into_iter()
        .map(|(d, n)| (d, n.id.as_str(), n.state))
        .collect();
    assert_eq!(
        flat,
        [
            (0, "main", AgentState::Running),
            (1, "a1", AgentState::Finished),
            (2, "b2", AgentState::StoppedEarly),
        ]
    );
    assert!(!s.tree.get("b2").unwrap().streaming);
    // Each agent's frames are its own stream; its parent's says it started and stopped.
    assert_eq!(
        kinds(s.stream("b2").unwrap()),
        [&ItemKind::Answer {
            text: "found".into(),
            live: true
        }]
    );
    let in_reader: Vec<_> = kinds(s.stream("a1").unwrap())
        .into_iter()
        .filter_map(|k| match k {
            ItemKind::Agent { id, phase, .. } => Some((id.as_str(), *phase)),
            _ => None,
        })
        .collect();
    // One row per subagent: its phase moves on, no second row.
    assert_eq!(in_reader, [("b2", AgentPhase::StoppedEarly)]);
    assert!(
        kinds(s.stream(MAIN).unwrap())
            .iter()
            .any(|k| matches!(k, ItemKind::Agent { id, .. } if id == "a1"))
    );
}

#[test]
fn an_unknown_parent_hangs_under_main() {
    let mut tree = AgentTree::new();
    tree.started("x1", "orphan", "nobody", "", 0);
    assert_eq!(tree.get("x1").unwrap().parent.as_deref(), Some(MAIN));
    assert_eq!(tree.subagents(), 1);
    assert_eq!(tree.running(), 1);
}
