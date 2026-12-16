//! Code programs in the background (`code_background`): only main's Code
//! takes `run_in_background`, with StopCode beside it; what a program
//! printed is a turn of main's own when it ends; StopCode and the end of
//! the conversation stop one unheard. Off, none of it is there.

use std::time::Duration;

use haest_core::{
    AssistantMessage, InputPart, LoopEvent, Message, ToolRef,
    caps::SubagentCaps,
    testing::{task_notifications, text_answer, tool_answer},
};
use haest_settings::Settings;
use serde_json::json;

use super::code_agents::{Fan, built, code, code_result, fan_out, settings};
use crate::{Runtime, testkit::Recorded};

fn on() -> Settings {
    Settings {
        code_background: true,
        ..settings(SubagentCaps::default())
    }
}

/// Main's call of Code with `program`, in the background.
fn behind(program: &str) -> AssistantMessage {
    let call = json!({ "code": program, "run_in_background": true, "description": "look around" });
    tool_answer(&[("c1", "Code", call)])
}

fn main_tool(rt: &Runtime<Recorded>, name: &str) -> Option<ToolRef> {
    let tools = rt.agent().deps().tools().tools();
    tools.iter().find(|t| t.name() == name).cloned()
}

/// The result main's model read for call `id`.
fn result_of(rt: &Runtime<Recorded>, id: &str) -> String {
    (rt.agent().history().iter())
        .find_map(|m| match m {
            Message::Tool(r) if r.tool_call_id == id => Some(r.content.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_mains_code_takes_run_in_background_with_stop_code_beside_it() {
    let model = Fan::new([], 1);
    let rt = built(settings(SubagentCaps::default()), &model).await;
    let params = main_tool(&rt, "Code").unwrap().parameters();
    assert!(params["properties"].get("run_in_background").is_none());
    assert!(main_tool(&rt, "StopCode").is_none());
    assert!(rt.background_code().is_none());
    rt.shut_down().await;

    let model = Fan::new([code(&fan_out(1))], 1);
    let mut rt = built(on(), &model).await;
    let params = main_tool(&rt, "Code").unwrap().parameters();
    assert_eq!(
        params["properties"]["run_in_background"]["type"],
        json!("boolean")
    );
    assert!(main_tool(&rt, "StopCode").is_some());
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    let offered = model.sub_code.lock().unwrap().clone();
    assert_eq!(offered.len(), 1, "one subagent, Code offered");
    // (Agent's own `run_in_background` is in its signature line.)
    assert!(
        !offered[0].contains("runs the program in the background"),
        "a subagent's Code runs nothing in the background"
    );
    let main_said = main_tool(&rt, "Code").unwrap().description();
    assert!(main_said.contains("runs the program in the background"));
    rt.shut_down().await;
}

/// Main starts a fan-out of two subagents in the background and ends its
/// turn; their answers come back as main's next turn, the printout a
/// foreground run returns.
#[tokio::test(flavor = "multi_thread")]
async fn a_programs_printout_arrives_as_a_turn_of_its_own() {
    let script = [
        behind(&fan_out(2)),
        text_answer("started"),
        text_answer("read it"),
    ];
    let model = Fan::new(script, 2);
    let mut rt = built(on(), &model).await;
    let end = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert!(end.error.is_none(), "{:?}", end.error);
    let told = code_result(&rt);
    assert!(
        told.contains("Code program c1 runs in the background"),
        "{told}"
    );

    let arrived = tokio::time::timeout(Duration::from_secs(10), rt.inbox_mut().wait()).await;
    assert_eq!(arrived, Ok(true), "the program's result arrives");
    let input = rt.next_agent_turn().expect("a turn for it");
    let [InputPart::Message(text)] = input.parts() else {
        panic!("one message: {input:?}");
    };
    let [told] = task_notifications(text).try_into().expect("one block");
    assert_eq!(
        (told.task_id.as_str(), told.status.as_deref()),
        ("c1", Some("completed")),
        "{text}"
    );
    assert_eq!(told.summary, "Code program c1 finished: look around");
    let result = told.result.unwrap_or_default();
    assert!(result.contains("→ together | together"), "{text}");
    let end = rt.run(input.clone(), &mut |_: LoopEvent| {}).await;
    assert!(end.error.is_none(), "{:?}", end.error);
    assert!(rt.background_code().unwrap().idle());
    let stopped = rt.shut_down().await;
    assert_eq!(stopped.programs, 0);
}

/// StopCode stops a program; what it would have printed never arrives.
#[tokio::test(flavor = "multi_thread")]
async fn stop_code_stops_a_program_unheard() {
    let script = [
        behind(&fan_out(1)),
        tool_answer(&[("s1", "StopCode", json!({ "id": "c1" }))]),
        text_answer("stopped"),
    ];
    // Its one subagent waits for five that never come.
    let model = Fan::new(script, 5);
    let mut rt = built(on(), &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(result_of(&rt, "s1"), "Stopped Code program c1.");
    let bg = rt.background_code().unwrap().clone();
    tokio::time::timeout(Duration::from_secs(3), bg.stopped())
        .await
        .expect("stopped at once");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rt.inbox().waiting(), 0, "nothing arrives");
    rt.shut_down().await;
}

/// The end of the conversation stops a program still running, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_the_conversation_stops_a_program() {
    let script = [behind(&fan_out(1)), text_answer("started")];
    let model = Fan::new(script, 5);
    let mut rt = built(on(), &model).await;
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(rt.background_code().unwrap().running(), ["c1"]);
    let stopped = rt.shut_down().await;
    assert_eq!(stopped.programs, 1);
    assert!(rt.background_code().unwrap().idle());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rt.inbox().waiting(), 0, "nothing arrives");
}

/// A host that waits for what is due (print mode, a session) waits for a
/// program's result as for a background subagent's answer: a program that
/// runs no subagent too.
#[cfg(feature = "session")]
#[tokio::test(flavor = "multi_thread")]
async fn a_program_running_is_an_answer_due() {
    use haest_session::Driven;

    let script = [behind("while (true) {}"), text_answer("started")];
    let model = Fan::new(script, 1);
    let mut rt = built(on(), &model).await;
    assert!(!rt.expecting());
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert!(rt.expecting(), "its program still runs");
    rt.shut_down().await;
    assert!(!rt.expecting());
}

/// T135: a Code program running in the background can wake main (its
/// result is due, and even print mode waits for it): a text reply then is
/// no real end, and gets no quiet nudge.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_running_can_wake_main() {
    let script = [behind("while (true) {}"), text_answer("started")];
    let model = Fan::new(script, 1);
    let mut rt = built(on(), &model).await;
    let hooks = rt.agent().deps().shared().hooks().clone();
    assert!(!hooks.can_wake(), "nothing started yet");
    let _ = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert!(hooks.can_wake(), "its program still runs");
    rt.shut_down().await;
    assert!(!hooks.can_wake());
}
