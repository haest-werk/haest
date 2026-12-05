//! A Code call in a durable run the process died in: a program that may
//! write is not run again, and its call is answered with what its inner
//! calls recorded; one that may only read runs again.
//!
//! What a program records, and the answer made from it, is in [`records`];
//! a program run again on resume in [`replay`]; a suspended turn in
//! [`suspend`]; a program in the background in [`background`]. The tools
//! they run over are in [`stand_ins`].

mod background;
mod newer;
mod records;
mod replay;
mod stand_ins;
mod suspend;

use haest_core::{
    Agent, AgentDeps, AgentOptions, LoopEvent, SharedDeps, StopReason, ToolRef, Tools,
    messages::{Message, ToolResultMessage},
    run::{MemoryRunStore, RunKey},
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::{BackgroundCode, CodeTool, testkit::MemWorkspace};

/// An agent whose tools are Code over `steps` and the steps themselves,
/// keeping its runs in `store`.
fn agent(p: &ScriptedProvider, store: &MemoryRunStore, steps: &[ToolRef]) -> Agent {
    agent_behind(p, store, steps, None)
}

/// [`agent`], its Code running programs in `background` when there is one.
fn agent_behind(
    p: &ScriptedProvider,
    store: &MemoryRunStore,
    steps: &[ToolRef],
    background: Option<&BackgroundCode>,
) -> Agent {
    let tools = Tools::from_iter(steps.iter().cloned()).with(code_tool(steps, background));
    let shared = SharedDeps::new(
        p.resolver(),
        "/p",
        MemWorkspace::from_files::<&str, &str>([]),
    )
    .with_run_store(store.clone());
    Agent::new(
        AgentDeps::new(shared, tools, ""),
        AgentOptions::new("scripted:m"),
    )
}

/// A Code tool over `steps`, with `background` when there is one.
fn code_tool(steps: &[ToolRef], background: Option<&BackgroundCode>) -> CodeTool {
    let names: Vec<&str> = steps.iter().map(|t| t.name()).collect();
    let code = CodeTool::new(names, Tools::from_iter(steps.iter().cloned()));
    match background {
        Some(background) => code.with_background(background.clone()),
        None => code,
    }
}

fn program(code: &str) -> haest_core::messages::AssistantMessage {
    tool_answer(&[("c1", "Code", json!({"code": code}))])
}

/// Drive `agent` on `key` until `signal` says a tool hung, then drop the run.
async fn kill_when(agent: &mut Agent, key: &RunKey, signal: &Notify) {
    let mut events = Vec::<LoopEvent>::new();
    tokio::select! {
        end = agent.run_durable(key, "go", &mut events) => {
            panic!("the run ended: {end:?}")
        }
        () = signal.notified() => {}
    }
}

/// What `p`'s first request sent as the Code call's result.
fn code_result(p: &ScriptedProvider) -> String {
    code_answer(p).content
}

/// The Code call's answer as the resumed model read it.
fn code_answer(p: &ScriptedProvider) -> ToolResultMessage {
    (p.requests()[0].messages.iter())
        .find_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == "c1" => Some(r.clone()),
            _ => None,
        })
        .expect("the Code call's result")
}

/// Run `code` over `steps` until `hung` says a call hangs, kill the run
/// there, and resume it in a new agent: the resumed model's Code result.
async fn killed_then_resumed(steps: &[ToolRef], code: &str, hung: &Notify) -> ToolResultMessage {
    call_killed_then_resumed(steps, json!({"code": code}), hung).await
}

/// [`killed_then_resumed`] for the Code call with `input`.
async fn call_killed_then_resumed(
    steps: &[ToolRef],
    input: Value,
    hung: &Notify,
) -> ToolResultMessage {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Code", input)])]);
    let mut first = agent(&p, &store, steps);
    let killed = kill_when(&mut first, &key, hung);
    tokio::time::timeout(std::time::Duration::from_secs(10), killed)
        .await
        .expect("a call hung");
    drop(first);
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, steps);
    let end = second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    code_answer(&p2)
}

/// haest's own lines of a Code result, after the fence.
fn own_lines(content: &str) -> String {
    super::own_lines(content).join("\n")
}

/// Run `code` over `steps` until `hung` says a call hangs, and suspend the
/// run there (a host stopping to go on later): the store it is kept in, and
/// its key.
async fn suspended(steps: &[ToolRef], code: &str, hung: &Notify) -> (MemoryRunStore, RunKey) {
    let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
    let p = ScriptedProvider::new([program(code)]);
    let mut first = agent(&p, &store, steps);
    let control = first.control();
    let mut events = Vec::<LoopEvent>::new();
    let suspend = async {
        hung.notified().await;
        control.suspend();
    };
    let run = async { tokio::join!(first.run_durable(&key, "go", &mut events), suspend) };
    let (end, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), run)
        .await
        .expect("the suspended run ends");
    assert_eq!(end.unwrap().stop_reason, StopReason::Aborted);
    (store, key)
}

/// [`suspended`], then resumed in a new agent: the resumed model's Code
/// result.
async fn suspended_then_resumed(steps: &[ToolRef], code: &str, hung: &Notify) -> ToolResultMessage {
    let (store, key) = suspended(steps, code, hung).await;
    let p2 = ScriptedProvider::new([text_answer("ok")]);
    let mut second = agent(&p2, &store, steps);
    second
        .run_durable(&key, "go", &mut Vec::<LoopEvent>::new())
        .await
        .unwrap();
    code_answer(&p2)
}

/// What the Code call of the run `key` in `store` recorded of its inner
/// calls, oldest first, each as `start <tool>`, `end <tool> ok` or
/// `end <tool> failed`.
fn inner_records(store: &MemoryRunStore, key: &RunKey) -> Vec<String> {
    let lines = store.lines(key);
    let records = (lines.iter()).filter_map(|l| serde_json::from_str::<Value>(l).ok());
    records
        .filter_map(|r| {
            let state = &r["state"];
            let (inner, name) = (state["inner"].as_str()?, state["name"].as_str()?);
            Some(match state["ok"].as_bool() {
                Some(true) => format!("{inner} {name} ok"),
                Some(false) => format!("{inner} {name} failed"),
                None => format!("{inner} {name}"),
            })
        })
        .collect()
}
