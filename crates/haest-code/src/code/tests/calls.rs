//! A run's tool calls: the cap on them, the gate they share, what they
//! spent, and what the result says of them.

use std::sync::Arc;

use serde_json::json;

use haest_core::{
    ToolRef, Tools,
    tool::{MAX_TOOL_OUTPUT, Tool, ToolOutput},
};

use super::{MAX_CALLS, arc, code_over, own_lines, probe, returned, run, run_in};
use crate::{
    VmCaps,
    testkit::{MemWorkspace, Probe, ctx},
};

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

/// haest's own lines grow with the tools a run called: the printout gives
/// way, so the result stays in one result's size, with every call counted
/// and the file of the whole printout still named.
#[tokio::test]
async fn a_run_over_many_tools_still_fits_one_result() {
    let tools: Vec<ToolRef> = (0..60)
        .map(|i| {
            let mut p = Probe::new(
                &format!("mcp__inventory__list_warehouse_items_{i:02}"),
                true,
                0,
            );
            p.answer = p.answer.with_structured(json!({"truncated": true}));
            p.output_schema = Some(json!({"type": "object"}));
            ToolRef::new(p)
        })
        .collect();
    let ws = MemWorkspace::from_files::<&str, &str>([]);
    let c = ctx(ws).with_spill_dir("/p/.spill");
    let code = code_over(Tools::from(tools), &[]);
    let program = "for (const n of TOOL_NAMES) await tools[n]({}); return 'x'.repeat(100000)";
    let out = run_in(&code, program, json!({}), &c).await;
    assert!(!out.is_error, "{}", out.content);
    let size = out.content.chars().count();
    assert!(size <= MAX_TOOL_OUTPUT, "{size} characters");
    let own = own_lines(&out.content);
    assert!(own.iter().any(|l| l.contains("/p/.spill/")), "{own:?}");
    // The calls are counted on the lines a run that made none does not have.
    let none = run_in(&code, "return 'x'.repeat(100000)", json!({}), &c).await;
    let none = own_lines(&none.content);
    assert!(none.iter().all(|l| l.contains("/p/.spill/")), "{none:?}");
    let of_calls: Vec<&&str> = own.iter().filter(|l| !l.contains("/p/.spill/")).collect();
    assert!(of_calls.iter().any(|l| l.contains("60")), "{of_calls:?}");
}

/// The call count says how many calls failed: the ones that threw in the
/// program. A call that resolved to its data is none, whatever the tool
/// called it (Bash's non-zero exit resolves, and the program reads
/// `exitCode`).
#[tokio::test]
async fn only_a_call_that_threw_counts_as_failed() {
    let tool = |name: &str, answer: ToolOutput| {
        let mut p = Probe::new(name, true, 0);
        p.answer = answer;
        p.output_schema = Some(json!({"type": "object"}));
        ToolRef::new(p)
    };
    let data = json!({"exitCode": 1});
    let code = code_over(
        Tools::from_iter([
            tool(
                "mcp__s__a",
                ToolOutput::text("ok").with_structured(data.clone()),
            ),
            tool(
                "mcp__s__b",
                ToolOutput::error("exit 1").with_structured(data),
            ),
            tool("mcp__s__c", ToolOutput::error("no such thing")),
        ]),
        &[],
    );
    let mut said = Vec::new();
    for name in ["mcp__s__a", "mcp__s__b", "mcp__s__c"] {
        let program =
            format!("return await tools.{name}({{}}).then(() => 'resolved', () => 'threw')");
        let out = run(&code, &program).await;
        let lines = own_lines(&out.content).join("\n").replace(name, "T");
        said.push((returned(&out), lines));
    }
    assert_eq!(said[0].0, Some(json!("resolved")));
    assert_eq!(said[1], said[0], "resolved: no failed call");
    assert_eq!(said[2].0, Some(json!("threw")));
    assert_ne!(said[2].1, said[0].1, "a call that threw is counted");
}

#[tokio::test]
async fn writes_run_one_at_a_time_reads_in_parallel() {
    let (w, r) = (
        probe("mcp__s__write", false, 20),
        probe("mcp__s__read", true, 20),
    );
    let all = |name: &str| format!("await Promise.all([1,2,3,4].map(() => tools.{name}({{}})))");
    let code = format!("{}; {}", all("mcp__s__write"), all("mcp__s__read"));
    let out = run(
        &code_over(vec![arc(&w), arc(&r)], &["mcp__s__write"]),
        &code,
    )
    .await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(w.peak(), 1);
    assert_eq!(r.peak(), 4);
}

/// A tool whose calls are each work of their own (a subagent) runs them
/// side by side though it is not read-only, past the read cap: its own
/// caps hold it.
#[tokio::test]
async fn calls_of_a_tool_that_runs_together_overlap_though_it_writes() {
    let mut fan = Probe::new("mcp__s__fan", false, 30);
    fan.together = true;
    let fan = Arc::new(fan);
    let code = "await Promise.all([...Array(10)].map(() => tools.mcp__s__fan({})))";
    let out = run(&code_over(vec![arc(&fan)], &["mcp__s__fan"]), code).await;
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(fan.calls(), 10);
    assert_eq!(fan.peak(), 10);
}

/// The description says how such calls run, and that they share the files,
/// only when one is callable: without one it reads as it always did. Its
/// fan-out names no tool (`tools.Name`): it holds for one with a cap, and
/// teaches none of a tool without.
#[test]
fn the_description_tells_of_calls_side_by_side_only_when_one_is_callable() {
    let line = "run side by side";
    let plain = code_over(
        vec![arc(&probe("mcp__s__write", false, 0))],
        &["mcp__s__write"],
    );
    assert!(!plain.description().contains(line));
    let mut fan = Probe::new("mcp__s__fan", false, 0);
    fan.together = true;
    let fans = code_over(Tools::from_iter([ToolRef::new(fan)]), &["mcp__s__fan"]);
    let said = fans.description();
    assert!(
        said.contains(&format!("Calls of mcp__s__fan {line}")),
        "{said}"
    );
    assert!(said.contains("tools.Name({...})"), "{said}");
    assert!(!said.contains("tools.mcp__s__fan("), "{said}");
    assert!(said.contains("write the same file race"), "{said}");
}

#[tokio::test]
async fn an_inner_tools_spend_is_folded_into_the_code_call() {
    let mut paid = Probe::new("mcp__s__paid", true, 0);
    paid.answer.cost_usd = Some(0.25);
    let out = run(
        &code_over(Tools::from_iter([ToolRef::new(paid)]), &[]),
        "await tools.mcp__s__paid({}); await tools.mcp__s__paid({})",
    )
    .await;
    assert_eq!(out.cost_usd, Some(0.5));
}

/// An inner tool's bill that is no real amount (a NaN, a refund) made the
/// Code call's spend a NaN, which the loop then counts as no price at all,
/// the real spend of the other calls with it; or lowered that spend.
#[tokio::test]
async fn an_inner_spend_that_is_no_real_amount_leaves_the_others_counted() {
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        let mut paid = Probe::new("mcp__s__paid", true, 0);
        paid.answer.cost_usd = Some(0.25);
        paid.answer.child_cost_usd = Some(0.5);
        let mut odd = Probe::new("mcp__s__odd", true, 0);
        odd.answer.cost_usd = Some(bad);
        odd.answer.child_cost_usd = Some(bad);
        let tools = Tools::from_iter([ToolRef::new(paid), ToolRef::new(odd)]);
        let out = run(
            &code_over(tools, &[]),
            "await tools.mcp__s__paid({}); await tools.mcp__s__odd({})",
        )
        .await;
        assert_eq!(
            (out.cost_usd, out.child_cost_usd),
            (Some(0.25), Some(0.5)),
            "an inner bill of {bad}"
        );
    }
}

/// Two inner bills summed past the largest float made the Code call's spend
/// `inf`, which the loop counts as no price: the calls cost nothing.
#[tokio::test]
async fn an_inner_spend_sum_stops_at_f64_max() {
    let mut paid = Probe::new("mcp__s__paid", true, 0);
    paid.answer.cost_usd = Some(f64::MAX);
    paid.answer.child_cost_usd = Some(f64::MAX);
    let out = run(
        &code_over(Tools::from_iter([ToolRef::new(paid)]), &[]),
        "await tools.mcp__s__paid({}); await tools.mcp__s__paid({})",
    )
    .await;
    assert_eq!(
        (out.cost_usd, out.child_cost_usd),
        (Some(f64::MAX), Some(f64::MAX))
    );
}
