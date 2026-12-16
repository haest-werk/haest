use haest_core::{
    Agent, AgentDeps, AgentOptions, SharedDeps, ShutWorkspace, StopReason, Tools,
    testing::ScriptedProvider,
};

use super::*;

/// A bare agent's control.
fn control() -> AgentControl {
    let model = ScriptedProvider::new([]);
    let shared = SharedDeps::new(model.resolver(), "/", ShutWorkspace);
    let deps = AgentDeps::new(shared, Tools::new(), "");
    Agent::new(deps, AgentOptions::new("scripted:m")).control()
}

fn steer(control: &AgentControl, text: &str, again: bool) -> Steer {
    Steer {
        id: control.steer(text),
        human: true,
        again,
        done: Vec::new(),
    }
}

/// Round 5 N5: what was left runs `again` only when every text that came
/// back has had its first try. A fresh text merged with one on its second
/// try gets a second try of its own; one a request between turns took
/// (answered, not withdrawn) does not count. `again` was any steer's,
/// taken before the withdraw: the fresh text came back after one try.
#[test]
fn it_runs_again_only_when_every_text_that_came_back_had_a_try() {
    let control = control();
    let end = TurnOutcome::new(StopReason::EndTurn);
    let merged = vec![steer(&control, "h1", true), steer(&control, "h2", false)];
    let (input, _, again) = withdrawn(&control, merged, &end).unwrap();
    assert_eq!(
        input,
        TurnInput::new().with_message("h1").with_message("h2")
    );
    assert!(!again, "h2 has had no second try");

    let taken = steer(&control, "h3", false);
    control.withdraw(taken.id);
    let left = vec![steer(&control, "h4", true), taken];
    let (input, _, again) = withdrawn(&control, left, &end).unwrap();
    assert_eq!(input, TurnInput::from("h4"));
    assert!(again, "only the texts that came back count");
}
