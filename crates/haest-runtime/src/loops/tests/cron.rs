//! T184: cron loops in the hub (on UTC, so the tests read the same in any
//! zone) and the three Cron tools.

use std::sync::{Arc, atomic::Ordering};

use chrono::FixedOffset;
use haest_core::{ShutWorkspace, tool::Tool};
use serde_json::{Value, json};

use super::*;

/// T0 is Fri 2027-01-15 08:00 UTC.
fn utc_hub() -> (LoopHub, Arc<std::sync::atomic::AtomicU64>, InboxQueue) {
    let (hub, now, queue) = hub();
    (hub.with_zone(FixedOffset::east_opt(0).unwrap()), now, queue)
}

fn cron(expr: &str) -> Cron {
    Cron::parse(expr).unwrap()
}

/// `tool` called with `input`: its text, or its error's.
async fn call(tool: &dyn Tool, input: Value) -> Result<String, String> {
    let Value::Object(input) = input else {
        panic!("not an object: {input}");
    };
    let ctx = haest_core::tool::ToolContext::new("/w", Arc::new(ShutWorkspace));
    match tool.execute(input, &ctx).await {
        Ok(out) if !out.is_error => Ok(out.content),
        Ok(out) => Err(out.content),
        Err(e) => Err(e.to_string()),
    }
}

#[tokio::test]
async fn a_cron_loop_runs_at_its_matches_and_makes_none_up() {
    let (hub, now, mut queue) = utc_hub();
    let task = hub.schedule("check", cron("*/10 * * * *"), true).unwrap();
    assert_eq!(task.runs, 0, "a cron loop makes no run when created");
    assert_eq!(task.next, Some(T0 + 10 * MIN));
    assert!(hub.armed());

    now.store(T0 + 10 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);
    hub.turn_over();

    // A long turn held the session past three matches: one run, then the
    // next match after now.
    now.store(T0 + 45 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1);
    assert_eq!(hub.next_due_in(), Some(5 * MIN));
    assert_eq!(hub.list()[0].runs, 2);
}

#[tokio::test]
async fn a_cron_loops_matches_are_skipped_while_its_last_run_is_unread() {
    let (hub, now, mut queue) = utc_hub();
    hub.schedule("check", cron("* * * * *"), true).unwrap();
    now.store(T0 + MIN, Ordering::Relaxed);
    hub.fire_due();
    now.store(T0 + 2 * MIN, Ordering::Relaxed);
    hub.fire_due();
    assert_eq!(runs(&mut queue), 1, "the second waited behind the first");
    assert_eq!(hub.list()[0].runs, 1);
}

#[tokio::test]
async fn a_one_shot_cron_loop_runs_once_and_ends() {
    let (hub, now, mut queue) = utc_hub();
    // Fri Jan 15 09:30.
    let task = hub
        .schedule("remind me", cron("30 9 15 1 *"), false)
        .unwrap();
    assert_eq!(task.next, Some(T0 + 90 * MIN));
    now.store(T0 + 90 * MIN, Ordering::Relaxed);
    hub.fire_due();
    let input = queue.take(&control()).expect("the run");
    let said = format!("{:?}", input.parts());
    assert!(said.contains("its only run"), "{said}");
    assert!(hub.list().is_empty(), "ended with its run");
    assert!(!hub.armed());
}

#[tokio::test]
async fn a_recurring_cron_loop_runs_once_more_after_seven_days_and_ends() {
    let (hub, now, mut queue) = utc_hub();
    hub.schedule("daily", cron("0 9 * * *"), true).unwrap();
    // Its first match past its life: Jan 22 09:00 (life ends at 08:00).
    now.store(T0 + LOOP_LIFE_MS + 60 * MIN, Ordering::Relaxed);
    hub.fire_due();
    let input = queue.take(&control()).expect("the last run");
    let said = format!("{:?}", input.parts());
    assert!(said.contains("its last run"), "{said}");
    assert!(hub.list().is_empty());
}

#[tokio::test]
async fn cron_create_schedules_in_claude_codes_shape() {
    let (hub, _, _queue) = utc_hub();
    let create = CronCreateTool(hub.clone());
    let schema = create.parameters();
    assert_eq!(schema["required"], json!(["cron", "prompt"]));
    for p in ["cron", "prompt", "recurring", "durable"] {
        assert!(schema["properties"][p].is_object(), "{p}");
    }
    assert_eq!(
        schema["properties"].as_object().unwrap().len(),
        4,
        "Claude Code's four parameters"
    );

    let said = call(
        &create,
        json!({"cron": "7 * * * *", "prompt": "check the deploy"}),
    )
    .await
    .unwrap();
    assert!(said.starts_with("Scheduled recurring job loop-1"), "{said}");
    assert!(said.contains("Next run:"), "{said}");
    assert!(said.contains("ends after 7 days"), "{said}");
    assert!(said.contains("lives in this process only"), "{said}");
    assert!(matches!(
        hub.list()[0].pace,
        Pace::Cron {
            recurring: true,
            ..
        }
    ));

    let said = call(
        &create,
        json!({"cron": "30 14 28 2 *", "prompt": "remind", "recurring": false, "durable": true}),
    )
    .await
    .unwrap();
    assert!(said.starts_with("Scheduled one-shot job loop-2"), "{said}");
    assert!(said.contains("runs once"), "{said}");
    assert!(
        said.contains("not durable"),
        "durable: true is answered honestly: {said}"
    );
}

#[tokio::test]
async fn cron_create_refuses_what_it_cannot_schedule() {
    let (hub, _, _queue) = utc_hub();
    let create = CronCreateTool(hub.clone());
    let bad = call(&create, json!({"cron": "61 * * * *", "prompt": "x"})).await;
    assert!(bad.unwrap_err().contains("minute"));
    let never = call(&create, json!({"cron": "0 0 30 2 *", "prompt": "x"})).await;
    assert!(never.unwrap_err().contains("matches no time"));
    let empty = call(&create, json!({"cron": "* * * * *", "prompt": "  "})).await;
    assert!(empty.is_err());
    assert!(call(&create, json!({"prompt": "x"})).await.is_err());
    assert!(hub.list().is_empty());
    while hub.list().len() < MAX_LOOPS {
        hub.start("c", Cadence::Every(MIN)).unwrap();
    }
    let full = call(&create, json!({"cron": "* * * * *", "prompt": "x"})).await;
    assert!(full.unwrap_err().contains("No room"));
}

#[tokio::test]
async fn cron_list_and_delete_see_every_loop() {
    let (hub, _, _queue) = utc_hub();
    let (list, delete) = (CronListTool(hub.clone()), CronDeleteTool(hub.clone()));
    assert_eq!(call(&list, json!({})).await.unwrap(), "No scheduled jobs.");

    hub.start("from /loop", Cadence::Every(5 * MIN)).unwrap();
    hub.schedule("weekdays", cron("3 9 * * 1-5"), true).unwrap();
    let listed = call(&list, json!({})).await.unwrap();
    let lines: Vec<&str> = listed.lines().collect();
    assert_eq!(lines.len(), 2, "{listed}");
    assert!(
        lines[0].starts_with("loop-1 - every 5m, next run"),
        "{listed}"
    );
    assert!(
        lines[1].starts_with("loop-2 - 3 9 * * 1-5 (recurring), next run"),
        "{listed}"
    );
    assert!(lines[1].ends_with(": weekdays"), "{listed}");

    let gone = call(&delete, json!({"id": "loop-2"})).await.unwrap();
    assert!(gone.starts_with("Cancelled job loop-2"), "{gone}");
    let missing = call(&delete, json!({"id": "loop-9"})).await.unwrap_err();
    assert!(missing.contains("No job loop-9"), "{missing}");
    assert!(missing.contains("loop-1"), "lists what there is: {missing}");
    assert_eq!(hub.list().len(), 1);
}
