//! What `Announced` holds of the calls the client was told of.

use std::slice;

use super::*;

/// The conversation's session, and its subagent `sub`'s.
fn sessions() -> (SessionId, SessionId) {
    let main = SessionId::from("s");
    let sub = subagent_session(&main, "sub");
    (main, sub)
}

/// An ask of `tool` on call `id`, of the subagent `agent` (None: the
/// conversation's own agent).
fn ask(tool: &str, id: &str, agent: Option<&str>) -> ApprovalRequest {
    let mut req = ApprovalRequest::new(tool, "go?").with_tool_use_id(id);
    req.agent = agent.map(str::to_string);
    req
}

/// A turn's end lets go of what its agent's calls held, the ones that
/// will never get a result too (a failed answer's, a durable run's
/// renamed ids): an agent still running keeps its own.
#[test]
fn a_turns_end_lets_go_of_its_agents_calls() {
    let (main, sub) = sessions();
    let calls = Announced::default();
    calls.told(&main, "stripped", "Bash", Some(&[]));
    calls.told(&sub, "running", "Bash", Some(&[]));
    calls.ended(&main);
    let stripped = calls.ask(&main, &ask("Bash", "stripped", None));
    assert!(stripped.is_none(), "it will never run");
    let running = calls.ask(&main, &ask("Bash", "running", Some("sub")));
    let (session, _) = running.expect("the subagent runs on");
    assert_eq!(session, sub);
}

/// Two agents' calls under one id (a provider that numbers its calls
/// per answer) are two calls: what one holds is never the other's. An
/// ask that names its agent is on its own; one that names none, which
/// could be either's, is on neither (the guard): it gets a call made
/// for it.
#[test]
fn two_agents_calls_under_one_id_hold_their_own() {
    let (main, sub) = sessions();
    let (a, b) = (
        ToolCallContent::from("diff A"),
        ToolCallContent::from("diff B"),
    );
    let calls = Announced::default();
    calls.told(&main, "call_0", "Write", Some(slice::from_ref(&a)));
    let mains = calls.ask(&main, &ask("Write", "call_0", None));
    assert_eq!(mains, Some((main.clone(), vec![a])));
    calls.told(&sub, "call_0", "Write", Some(slice::from_ref(&b)));
    let subs = calls.ask(&main, &ask("Write", "call_0", Some("sub")));
    assert_eq!(subs, Some((sub, vec![b])));
    let either = calls.ask(&main, &ask("Write", "call_0", None));
    assert_eq!(either, None, "an unnamed ask could be either's");
}

/// GUARD: an ask is never shown on a call of another tool, whatever its
/// id: it is not about that call.
#[test]
fn an_ask_is_never_on_a_call_of_another_tool() {
    let (main, _) = sessions();
    let calls = Announced::default();
    calls.told(&main, "call_0", "Agent", Some(&[]));
    assert_eq!(calls.ask(&main, &ask("Bash", "call_0", None)), None);
    assert!(calls.ask(&main, &ask("Agent", "call_0", None)).is_some());
}

/// An ask on a call marks it, and its result hands back what it held
/// before the ask, once.
#[test]
fn a_call_that_ran_hands_back_what_it_held_once() {
    let (main, _) = sessions();
    let calls = Announced::default();
    let diff = ToolCallContent::from("the diff");
    calls.told(&main, "c", "Edit", Some(slice::from_ref(&diff)));
    calls.told(&main, "c", "Edit", None);
    let (_, held) = calls.ask(&main, &ask("Edit", "c", None)).expect("told");
    assert_eq!(held, [diff]);
    let ran = calls.ran(&main, "c").expect("told");
    assert_eq!(ran.before_ask(), Some(held));
    assert!(calls.ran(&main, "c").is_none());
    calls.told(&main, "d", "Edit", Some(&[]));
    let ran = calls.ran(&main, "d").expect("told");
    assert_eq!(ran.before_ask(), None, "no ask: nothing to put back");
}
