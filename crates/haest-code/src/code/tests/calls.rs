//! The cap on a run's tool calls, and what the result says of the calls.

use serde_json::json;

use haest_core::{Tools, tool::Tool};

use super::{MAX_CALLS, arc, code_over, probe, returned, run};
use crate::{VmCaps, code::OUTPUT_END};

/// haest's own lines, after the fence.
fn own_lines(content: &str) -> Vec<&str> {
    let at = content.find(OUTPUT_END).expect("a fence");
    content[at + OUTPUT_END.len()..]
        .lines()
        .filter(|l| !l.is_empty())
        .collect()
}

#[tokio::test]
async fn tool_calls_stop_at_the_cap_per_run() {
    let ping = probe("mcp__s__ping", true, 0);
    let code =
        "let n = 0; try { for (;;) { await tools.mcp__s__ping({}); n++ } } catch (e) {} return n";
    let out = run(&code_over(vec![arc(&ping)], &[]), code).await;
    assert_eq!(returned(&out), Some(json!(MAX_CALLS)));
    assert_eq!(ping.calls(), MAX_CALLS);
    // The caps set another.
    let few = code_over(vec![arc(&ping)], &[]).with_caps(VmCaps::default().with_max_calls(3));
    assert_eq!(returned(&run(&few, code).await), Some(json!(3)));
}

/// A program that settles its calls together never sees the cap's throw:
/// the result says how many calls the cap refused, so the model does not
/// read two answers of five as all there is.
#[tokio::test]
async fn calls_the_cap_refused_are_counted_after_the_fence() {
    let ping = probe("mcp__s__ping", true, 0);
    let few = code_over(vec![arc(&ping)], &[]).with_caps(VmCaps::default().with_max_calls(2));
    let settled = |n: usize| {
        format!(
            "const rs = await Promise.allSettled(Array.from({{ length: {n} }}, () => tools.mcp__s__ping({{}})))
             return rs.filter(r => r.status === 'fulfilled').length"
        )
    };
    let under = run(&few, &settled(2)).await;
    let over = run(&few, &settled(7)).await;
    assert_eq!(returned(&over), Some(json!(2)));
    assert_eq!(ping.calls(), 4, "two a run");
    let (under, over) = (own_lines(&under.content), own_lines(&over.content));
    let said: Vec<&&str> = over.iter().filter(|l| !under.contains(l)).collect();
    assert_eq!(said.len(), 1, "one line more: {over:?}");
    assert!(said[0].contains('5'), "the five refused: {}", said[0]);
}

/// The model is told the cap its runs are held to: the caps' own.
#[test]
fn the_description_states_the_cap_the_caps_set() {
    let said = |calls: usize| {
        code_over(Tools::new(), &[])
            .with_caps(VmCaps::default().with_max_calls(calls))
            .description()
    };
    assert_eq!(said(123_457).replace("123457", "987651"), said(987_651));
}
