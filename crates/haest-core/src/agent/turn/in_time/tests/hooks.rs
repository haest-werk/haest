//! A host's hook running across the cap: cut there like the step's model
//! call and tools, and a flush before effects that outlasts the cap.

use crate::testing::text_answer;

use super::*;

#[tokio::test(start_paused = true)]
async fn a_hook_running_across_the_cap_is_cut_there_and_the_turn_ends_on_time() {
    for at in [At::BeforeModelCall, At::AfterModelCall, At::BeforeTurnEnd] {
        let echoes = Arc::default();
        let answer = match at {
            At::BeforeTurnEnd => text_answer("done"),
            _ => tool_answer(&[("c1", "Echo", json!({}))]),
        };
        let p = ScriptedProvider::new([answer, text_answer("never asked")]);
        let mut agent = agent(p.clone(), vec![counted(&echoes)], &ledger());
        agent.map_deps(|d| d.with_hooks(WaitsAt(at)));
        let start = Instant::now();
        let end = agent.run("go", &mut Vec::new()).await;
        assert_eq!(start.elapsed(), CAP, "{at:?}");
        assert!(capped_on_time(&end), "{at:?}: {end:?}");
        check_pairs(agent.history().to_vec()).unwrap();
        let asked = usize::from(at != At::BeforeModelCall);
        assert_eq!(p.requests().len(), asked, "{at:?}");
        assert_eq!(echoes.load(Ordering::SeqCst), 0, "{at:?}");
        if at == At::AfterModelCall {
            let c1 = result(&agent, "c1");
            assert_eq!((c1.content.as_str(), c1.is_error), (CUT, true));
        }
    }
}

/// A host whose flush before a batch with side effects takes `.0`: it has
/// no cancel to heed.
struct SlowFlush(Duration);

#[async_trait]
impl AgentHooks for SlowFlush {
    async fn before_effects(&self) {
        tokio::time::sleep(self.0).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_a_flush_held_past_the_cap_is_answered_cut_not_stopped_by_the_user() {
    let echoes = Arc::default();
    let p = ScriptedProvider::new([tool_answer(&[("c1", "Echo", json!({}))])]);
    let mut agent = agent(p, vec![counted(&echoes)], &ledger());
    let flush = CAP + CUT_GRACE / 2;
    agent.map_deps(|d| d.with_hooks(SlowFlush(flush)));
    let start = Instant::now();
    let end = agent.run("go", &mut Vec::new()).await;
    assert_eq!(start.elapsed(), flush);
    assert!(capped_on_time(&end), "{end:?}");
    let c1 = result(&agent, "c1");
    assert_eq!((c1.content.as_str(), c1.is_error), (CUT, true));
    assert_eq!(echoes.load(Ordering::SeqCst), 0, "c1 never ran");
    check_pairs(agent.history().to_vec()).unwrap();
}
