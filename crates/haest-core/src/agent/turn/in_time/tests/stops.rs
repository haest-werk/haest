//! A turn stopped inside the grace the cap gives its step (the human's Esc,
//! a parent's stop), and steering a cut step had taken: the history stays
//! paired, and nothing queued is lost.

use std::sync::OnceLock;

use crate::{
    AgentControl, END_TURN, messages::MediaPart, session::INTERRUPTED, testing::text_answer,
    tool_exec::CANCELLED,
};

use super::*;

/// A tool that, cut at the cap, steers and stops the turn, then lands its
/// own result: the human pressed Esc inside the grace.
fn stops_the_turn_when_cut(control: &Arc<OnceLock<AgentControl>>) -> ToolRef {
    let control = control.clone();
    FnTool::arc("Stop", false, move |_, ctx| {
        let control = control.clone();
        async move {
            ctx.cancel().cancelled().await;
            let control = control.get().expect("set before the turn ran");
            control.steer("more");
            control.abort();
            Ok(ToolOutput::text("stopped"))
        }
    })
}

#[tokio::test(start_paused = true)]
async fn a_turn_stopped_inside_the_grace_answers_the_calls_it_kept_from_running_cancelled() {
    let (control, echoes) = (Arc::new(OnceLock::new()), Arc::default());
    let p = ScriptedProvider::new([tool_answer(&[
        ("c1", "Stop", json!({})),
        ("c2", "Echo", json!({})),
    ])]);
    let tools = vec![stops_the_turn_when_cut(&control), counted(&echoes)];
    let mut agent = agent(p, tools, &ledger());
    control.set(agent.control()).unwrap();
    let end = agent.run("go", &mut Vec::new()).await;
    check_pairs(agent.history().to_vec()).unwrap();
    assert_eq!(end.stop_reason, StopReason::Aborted);
    assert_eq!(result(&agent, "c1").content, "stopped");
    let c2 = result(&agent, "c2");
    assert_eq!((c2.content.as_str(), c2.is_error), (CANCELLED, true));
    assert_eq!(echoes.load(Ordering::SeqCst), 0, "c2 never ran");
}

#[tokio::test(start_paused = true)]
async fn a_turn_stopped_inside_the_grace_of_a_tool_that_never_returns_answers_it_interrupted() {
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Hang", json!({}))])]);
    let mut agent = agent(p, vec![hangs()], &ledger());
    let (control, mut events) = (agent.control(), Vec::new());
    let esc = async {
        tokio::time::sleep(CAP + CUT_GRACE / 2).await;
        control.abort();
    };
    let start = Instant::now();
    let (end, ()) = tokio::join!(agent.run("go", &mut events), esc);
    assert_eq!(start.elapsed(), CAP + CUT_GRACE);
    check_pairs(agent.history().to_vec()).unwrap();
    assert_eq!(end.stop_reason, StopReason::Aborted);
    let c1 = result(&agent, "c1");
    assert_eq!((c1.content.as_str(), c1.is_error), (INTERRUPTED, true));
}

/// A host that steers once an answer lands, and whose media for that
/// steering never loads: it ignores its cancel.
struct StuckSteering;

#[async_trait]
impl AgentHooks for StuckSteering {
    async fn after_model_call(
        &self,
        agent: &mut Agent,
        _: &AssistantMessage,
        _: &CancellationToken,
    ) -> Result<(), BoxError> {
        agent.control().steer("more");
        Ok(())
    }
    async fn attach_media(
        &self,
        text: &str,
        _: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == "more" {
            std::future::pending::<()>().await;
        }
        (Vec::new(), Vec::new())
    }
}

#[tokio::test(start_paused = true)]
async fn steering_a_cut_step_was_landing_stays_queued_when_the_step_is_dropped() {
    let echoes = Arc::default();
    let p = ScriptedProvider::new([
        tool_answer(&[("c1", "Echo", json!({}))]),
        text_answer("never asked"),
    ]);
    let mut agent = agent(p, vec![counted(&echoes)], &ledger());
    agent.map_deps(|d| d.with_hooks(StuckSteering));
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP + CUT_GRACE);
    assert!(capped_on_time(&end), "{end:?}");
    check_pairs(agent.history().to_vec()).unwrap();
    assert_eq!(agent.control().take_queued().as_deref(), Some("more"));
}

/// T68 review B1: steering queued while a sole EndTurn runs across the cap
/// is not read: the turn ends on the cap, the steering still queued.
#[tokio::test(start_paused = true)]
async fn steering_queued_while_the_explicit_end_runs_across_the_cap_stays_queued() {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let steers = control.clone();
    let end_turn = FnTool::arc(END_TURN, true, move |_, ctx| {
        let steers = steers.clone();
        async move {
            steers.get().expect("set before the turn ran").steer("more");
            ctx.cancel().cancelled().await;
            Ok(ToolOutput::text("complete"))
        }
    });
    let p = ScriptedProvider::new([
        tool_answer(&[("end", END_TURN, json!({"status": "complete"}))]),
        text_answer("never asked"),
    ]);
    let options = AgentOptions::new("fake:m1").with_explicit_end_turn(true);
    let mut agent = agent_on(p.clone(), vec![end_turn], &ledger(), options);
    control.set(agent.control()).unwrap();
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP);
    assert!(capped_on_time(&end), "{end:?}");
    check_pairs(agent.history().to_vec()).unwrap();
    assert_eq!(p.requests().len(), 1);
    let users = (agent.history().iter())
        .filter(|m| matches!(m, Message::User(_)))
        .count();
    assert_eq!(users, 1, "only the input: the steering did not land");
    assert_eq!(agent.control().take_queued().as_deref(), Some("more"));
}

/// A host whose media for "more" loads until its cancel fires.
struct LoadsUntilCut;

#[async_trait]
impl AgentHooks for LoadsUntilCut {
    async fn attach_media(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> (Vec<MediaPart>, Vec<String>) {
        if text == "more" {
            cancel.cancelled().await;
        }
        (Vec::new(), Vec::new())
    }
}

/// T68 review 2, B1: the cap reached while the steering's media loads at the
/// explicit end: the turn ends on the cap, the steering back in the queue.
#[tokio::test(start_paused = true)]
async fn steering_whose_media_loads_across_the_cap_at_the_end_stays_queued() {
    let control = Arc::new(OnceLock::<AgentControl>::new());
    let steers = control.clone();
    let end_turn = FnTool::arc(END_TURN, true, move |_, _| {
        let steers = steers.clone();
        async move {
            steers.get().expect("set before the turn ran").steer("more");
            Ok(ToolOutput::text("complete"))
        }
    });
    let p = ScriptedProvider::new([
        tool_answer(&[("end", END_TURN, json!({"status": "complete"}))]),
        text_answer("never asked"),
    ]);
    let options = AgentOptions::new("fake:m1").with_explicit_end_turn(true);
    let mut agent = agent_on(p.clone(), vec![end_turn], &ledger(), options);
    agent.map_deps(|d| d.with_hooks(LoadsUntilCut));
    control.set(agent.control()).unwrap();
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), CAP);
    assert!(capped_on_time(&end), "{end:?}");
    check_pairs(agent.history().to_vec()).unwrap();
    assert_eq!(p.requests().len(), 1);
    let users = (agent.history().iter())
        .filter(|m| matches!(m, Message::User(_)))
        .count();
    assert_eq!(users, 1, "only the input: the steering did not land");
    assert_eq!(agent.control().take_queued().as_deref(), Some("more"));
}
