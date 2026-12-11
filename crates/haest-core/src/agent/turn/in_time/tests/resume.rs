//! A resumed durable run is under its time cap from its first poll: the
//! host's hook it asks again, the calls it redoes and the boundary after
//! them are one raced step, cut when the cap was reached before the stop.

use tokio::time::timeout;

use super::*;
use crate::testing::text_answer;

/// Takes [`NAP`] of the clock, then answers.
fn naps() -> ToolRef {
    FnTool::arc("Nap", false, |_, _| async {
        tokio::time::sleep(NAP).await;
        Ok(ToolOutput::text("rested"))
    })
}

/// Past the cap: a run that napped this long before its stop resumes out
/// of time.
const NAP: Duration = Duration::from_secs(70);

/// Read-only, so a resume runs its call again: the first run never
/// returns, a later one answers. Counts its runs.
fn looks_once(runs: &Arc<AtomicUsize>) -> ToolRef {
    let runs = runs.clone();
    FnTool::arc("Look", true, move |_, _| {
        let first = runs.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if first {
                std::future::pending::<()>().await;
            }
            Ok(ToolOutput::text("looked"))
        }
    })
}

/// `agent` keeping its runs in `store`.
fn durable(mut agent: Agent, store: &MemoryRunStore) -> Agent {
    let store = store.clone();
    agent.map_deps(|d| d.with_run_store(store));
    agent
}

/// `first` runs `key` on `store` under a cap far off and dies `after` in,
/// mid-step.
async fn killed_after(mut first: Agent, store: &MemoryRunStore, key: &RunKey, after: Duration) {
    first = durable(first, store);
    first.map_deps(|d| d.with_turn_caps(turn_caps(|c| c.max_turn_time = 10 * CAP)));
    let killed = timeout(after, first.run_durable(key, "go", &mut Vec::new())).await;
    assert!(killed.is_err(), "the run was to die mid-step");
}

#[tokio::test(start_paused = true)]
async fn a_resume_already_past_its_time_cap_runs_no_call_again_and_answers_it_cut() {
    let (store, key, looks) = (MemoryRunStore::new(), RunKey::new("job"), Arc::default());
    let tools = || vec![naps(), looks_once(&looks)];
    let p = ScriptedProvider::new([tool_answer(&[
        ("c0", "Nap", json!({})),
        ("c1", "Look", json!({})),
    ])]);
    // The run naps past the resume's cap, then dies in Look.
    killed_after(agent(p, tools(), &ledger()), &store, &key, NAP + CUT_GRACE).await;

    let p2 = ScriptedProvider::new([]);
    let mut again = durable(agent(p2.clone(), tools(), &ledger()), &store);
    let end = again
        .run_durable(&key, "go", &mut Vec::new())
        .await
        .unwrap();
    assert_eq!(end.served, Served::Resumed);
    assert_eq!(end.limit, Some(Limit::TurnTime(CAP)));
    assert_eq!(looks.load(Ordering::SeqCst), 1, "c1 never ran again");
    let c1 = result(&again, "c1");
    assert_eq!((c1.content.as_str(), c1.is_error), (CUT, true));
    assert!(p2.requests().is_empty());
    check_pairs(again.history().to_vec()).unwrap();
}

/// A run that died in a hook about its last answer asks it again on resume:
/// the records cannot say it returned.
#[tokio::test(start_paused = true)]
async fn a_resume_whose_hook_runs_across_the_cap_is_cut_there() {
    for at in [At::AfterModelCall, At::BeforeTurnEnd] {
        let (store, key) = (MemoryRunStore::new(), RunKey::new("job"));
        let answer = match at {
            At::BeforeTurnEnd => text_answer("done"),
            _ => tool_answer(&[("c1", "Hang", json!({}))]),
        };
        let hooked = |p: ScriptedProvider| {
            let mut agent = agent(p, vec![hangs()], &ledger());
            agent.map_deps(|d| d.with_hooks(WaitsAt(at)));
            agent
        };
        killed_after(
            hooked(ScriptedProvider::new([answer])),
            &store,
            &key,
            CUT_GRACE,
        )
        .await;

        let mut again = durable(hooked(ScriptedProvider::new([])), &store);
        let (start, mut events) = (Instant::now(), Vec::new());
        let going = again.resume_durable(&key, &mut events);
        let end = timeout(2 * CAP, going).await.expect("the cap cut the hook");
        assert_eq!(start.elapsed(), CAP, "{at:?}");
        assert_eq!(end.unwrap().limit, Some(Limit::TurnTime(CAP)), "{at:?}");
        check_pairs(again.history().to_vec()).unwrap();
        if at == At::AfterModelCall {
            let c1 = result(&again, "c1");
            assert_eq!((c1.content.as_str(), c1.is_error), (CUT, true));
        }
    }
}
