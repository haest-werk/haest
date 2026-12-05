//! A subagent's calls and the asks on them, as an editor is told them: on
//! the subagent's own child session for a client that takes subagents,
//! else not at all, its asks on calls of their own.

use agent_client_protocol::v1::schema::{ClientCapabilities, SubagentCapabilities};
use serde_json::json;

use super::{permission::asks, support::first_user, *};

/// A model whose main agent hands `SUBTASK` to a subagent (call `main`),
/// and whose subagent runs `rm -rf build` (call `sub`), which asks.
fn a_subagent_that_deletes(main: &'static str, sub: &'static str) -> FakeModel {
    let (mut main_calls, mut sub_calls) = (0, 0);
    FakeModel::routed(move |body| {
        let (n, first, last) = if first_user(body).contains("SUBTASK") {
            sub_calls += 1;
            let rm = json!({"command": "rm -rf build", "description": "clean"});
            (sub_calls, (sub, "Bash", rm), "sub done")
        } else {
            main_calls += 1;
            let task = json!({"description": "sub", "prompt": "SUBTASK: clean up"});
            (main_calls, (main, "Agent", task), "all done")
        };
        Some(match n {
            1 => Reply::ToolWithId(first.0.into(), first.1.into(), first.2),
            _ => Reply::Text(last.into()),
        })
    })
}

/// The sessions the client was told of call `id` on, each once, in order.
fn told_on<'a>(seen: &'a [Seen], id: &str) -> Vec<&'a str> {
    let mut sessions: Vec<&str> = Vec::new();
    for s in seen {
        if let Seen::Update(u, session) = s
            && u["toolCallId"] == id
            && !sessions.contains(&session.as_str())
        {
            sessions.push(session);
        }
    }
    sessions
}

/// How many times the client was told call `id` anew (a `tool_call`) on
/// `session`.
fn new_calls(seen: &[Seen], id: &str, session: &str) -> usize {
    let new = seen.iter().filter(|s| match s {
        Seen::Update(u, on) => kind(s) == "tool_call" && u["toolCallId"] == id && on == session,
        Seen::Asked(_) => false,
    });
    new.count()
}

/// What a client that takes subagents says it takes.
fn takes_subagents() -> InitializeRequest {
    let caps = ClientCapabilities::new().subagents(SubagentCapabilities::new());
    v1().client_capabilities(caps)
}

/// For a client that takes subagents, a subagent's calls go out on its own
/// child session, and so does an ask on one: the client finds the call the
/// ask is on in the session the ask names.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_on_a_subagents_call_goes_out_on_the_subagents_session() {
    let home = Home::new("acp-sub-ask");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = a_subagent_that_deletes("call-main", "call-sub");
    home.serve(&model);

    let flags = ["--tools", "bash", "--agents"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, takes_subagents(), "clean up").await?;
        let asked = asks(&seen);
        let ask = asked
            .iter()
            .find(|(_, a)| a["toolCall"]["toolCallId"] == "call-sub");
        let &(_, ask) = ask.unwrap_or_else(|| panic!("the call never asked: {seen:#?}"));
        let (main, sub) = (told_on(&seen, "call-main"), told_on(&seen, "call-sub"));
        assert_eq!(sub.len(), 1, "{seen:#?}");
        assert_ne!(sub, main, "a subagent's call is on its session");
        assert_eq!(ask["sessionId"], sub[0], "{ask:#}");
        Ok(())
    })
    .await;
    assert!(!home.0.join("w/build").exists(), "the allowed command ran");
}

/// A provider that numbers its calls per answer gives the main agent's
/// Agent call and its subagent's Bash call one id. The subagent's ask is
/// on its own call, in its own session, whose title is the command the
/// human allows; and the main agent's call, still running, is told once.
#[tokio::test(flavor = "multi_thread")]
async fn a_subagents_ask_under_its_parents_call_id_is_on_its_own_call() {
    let home = Home::new("acp-sub-same-id");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = a_subagent_that_deletes("call_0", "call_0");
    home.serve(&model);

    let flags = ["--tools", "bash", "--agents"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, takes_subagents(), "clean up").await?;
        let on = told_on(&seen, "call_0");
        let [main, sub] = on[..] else {
            panic!("call_0 not told on two sessions: {seen:#?}");
        };
        let [(_, ask)] = asks(&seen)[..] else {
            panic!("not one ask: {seen:#?}");
        };
        assert_eq!(ask["sessionId"], sub, "on the subagent's call: {ask:#}");
        assert_eq!(ask["toolCall"]["toolCallId"], "call_0", "{ask:#}");
        assert_eq!(new_calls(&seen, "call_0", main), 1, "{seen:#?}");
        Ok(())
    })
    .await;
    assert!(!home.0.join("w/build").exists(), "the allowed command ran");
}

/// For a client that takes no subagents (as 0.11.1 already got wrong), a
/// subagent's ask under the id of a main agent's call is on a call made
/// for it, titled with the command, never on the main agent's call.
#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_subagents_ask_under_its_parents_call_id_is_on_a_call_of_its_own() {
    let home = Home::new("acp-sub-same-id-hidden");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = a_subagent_that_deletes("call_0", "call_0");
    home.serve(&model);

    let flags = ["--tools", "bash", "--agents"];
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        let seen = one_prompt(&cx, &mut told, &cwd, v1(), "clean up").await?;
        let [main] = told_on(&seen, "call_0")[..] else {
            panic!("call_0 not told on one session: {seen:#?}");
        };
        let [(at, ask)] = asks(&seen)[..] else {
            panic!("not one ask: {seen:#?}");
        };
        let id = &ask["toolCall"]["toolCallId"];
        assert_ne!(id, "call_0", "on the main agent's call: {ask:#}");
        let made = updates(&seen[..at], "tool_call");
        let made = made.iter().find(|c| c["toolCallId"] == *id);
        let made = made.unwrap_or_else(|| panic!("the client never got {id}: {seen:#?}"));
        assert_eq!(made["title"], "rm -rf build", "{made:#}");
        assert_eq!(new_calls(&seen, "call_0", main), 1, "{seen:#?}");
        Ok(())
    })
    .await;
}
