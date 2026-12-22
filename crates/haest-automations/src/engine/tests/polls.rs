use super::*;

const RED: &str = "\
name: x
on:
  poll: { run: gh, every: 1m }
if: event.text == 'red'
steps:
  - run: fix
";

#[test]
fn a_poll_fires_when_it_becomes_true_and_not_again_while_it_stays() {
    let mut world = World::new(&[RED]);
    assert_eq!(world.poll("green"), 0);
    assert_eq!(world.poll("red"), 1);
    world.end(true);
    for _ in 0..180 {
        assert_eq!(world.poll("red"), 0);
    }
    assert_eq!(world.log("x").pop(), Some((What::StillTrue, 180)));
    assert_eq!(world.poll("green"), 0);
    assert_eq!(world.poll("red"), 1, "armed again once it was false");
}

#[test]
fn one_that_is_true_from_the_start_fires() {
    assert_eq!(World::new(&[RED]).poll("red"), 1);
}

#[test]
fn it_must_hold_for_as_long_as_the_rule_says() {
    let mut world = World::new(&[&RED.replace("1m }", "1m, for: 2m }")]);
    assert_eq!(world.poll("red"), 0);
    assert_eq!(world.last("x"), What::Holding);
    assert_eq!(world.poll("green"), 0, "it flapped: the time starts anew");
    assert_eq!(world.poll("red"), 0);
    assert_eq!(world.poll("red"), 0);
    assert_eq!(world.poll("red"), 1);
}

#[test]
fn a_poll_with_no_condition_fires_on_each_change() {
    let mut world = World::new(&[&RED.replace("if: event.text == 'red'\n", "")]);
    assert_eq!(world.poll("a"), 0, "the first answer changes nothing");
    assert_eq!(world.poll("a"), 0);
    assert_eq!(world.last("x"), What::Unchanged);
    assert_eq!(world.poll("b"), 1);
    let (step, work) = world.steps[0].clone();
    assert_eq!(input(&work)["event"]["text"], "b");
    world.end_step(&step, true);
    assert_eq!(world.poll("b"), 0);
}

/// E9: what comes in its cooldown is late, not lost.
#[test]
fn a_rise_in_the_cooldown_fires_after_it() {
    let yaml = RED.replace("1m }", "1m }\n  cooldown: 5m");
    let mut world = World::new(&[&yaml]);
    assert_eq!(world.poll("red"), 1);
    world.end(true);
    assert_eq!(world.poll("green"), 0);
    for _ in 0..3 {
        assert_eq!(world.poll("red"), 0);
        assert_eq!(world.last("x"), What::Cooldown);
    }
    assert_eq!(world.poll("red"), 1);
}

#[test]
fn a_failed_poll_changes_nothing_and_is_tried_less_often() {
    let mut world = World::new(&[RED]);
    assert_eq!(world.poll("red"), 1);
    world.end(true);
    for n in 0..5 {
        world.pass(HOUR);
        world.answer(if n % 2 == 0 {
            Err("timed out".into())
        } else {
            Ok(Answer::new(1, "", "no network"))
        });
    }
    let told = |n: &Notice| matches!(n, Notice::SourceFails { .. });
    assert_eq!(world.notices.iter().filter(|n| told(n)).count(), 1);
    assert!(world.engine.next_deadline().unwrap() - world.now > 10 * MINUTE);
    world.pass(HOUR);
    assert_eq!(world.poll("red"), 0, "it was true before the network went");
}

#[test]
fn an_exit_code_alone_is_an_answer_when_the_condition_reads_it() {
    let mut world = World::new(&[&RED.replace("event.text == 'red'", "event.exit_code == 0")]);
    world.answer(Ok(Answer::new(1, "", "")));
    assert_eq!(world.last("x"), What::NoMatch { condition: 1 });
    assert_eq!(world.poll(""), 1);
    // The same silence says nothing to a condition that reads the text.
    let mut world = World::new(&[&RED.replace("event.text == 'red'", "event.json.ok")]);
    world.answer(Ok(Answer::new(6, "", "")));
    assert!(matches!(world.last("x"), What::SourceFailed { .. }));
}

#[test]
fn a_condition_that_cannot_be_read_pauses_the_rule_and_says_so() {
    let mut world = World::new(&[&RED.replace("event.text == 'red'", "event.json.ok")]);
    for _ in 0..3 {
        assert_eq!(world.poll("{}"), 0);
        assert!(matches!(world.last("x"), What::ConditionFailed { .. }));
    }
    assert!(matches!(world.notices[..], [Notice::PausedOnErrors { .. }]));
    assert!(world.engine.status("x").unwrap().paused);
    world.pass(HOUR);
    assert!(world.polls.is_empty(), "a paused rule asks nothing");
    let effects = world.engine.resume(world.now, "x");
    world.take(effects);
    assert_eq!(world.poll("{\"ok\": true}"), 1);
}

const ISSUES: &str = "\
name: x
on:
  poll: { run: gh, every: 1m, each: event.json, key: item.n }
if: item.open
steps:
  - run: look
";

fn issues(open: &[u32]) -> String {
    let all: Vec<_> = (1..=9)
        .map(|n| json!({ "n": n, "open": open.contains(&n) }))
        .collect();
    Value::from(all).to_string()
}

#[test]
fn each_new_item_is_an_event_of_its_own_and_only_once() {
    let mut world = World::new(&[ISSUES]);
    assert_eq!(world.poll(&issues(&[1, 2])), 0, "what is there is learned");
    assert_eq!(world.last("x"), What::Learned { items: 2 });
    assert_eq!(world.poll(&issues(&[1, 2, 3, 4])), 1, "one run at a time");
    assert_eq!(input(&world.steps[0].1)["item"]["n"], 3);
    world.end(true);
    assert_eq!(input(&world.steps[0].1)["item"]["n"], 4);
    world.end(true);
    assert_eq!(world.poll(&issues(&[1, 2, 3, 4])), 0);
    let closed = What::NoMatch { condition: 1 };
    assert_eq!(world.last("x"), closed, "the others are not open");
    assert_eq!(world.poll("[]"), 0);
    assert_eq!(
        world.poll(&issues(&[1, 5])),
        1,
        "one gone and back is known"
    );
    let yaml = ISSUES.replace("key: item.n", "key: item.n, initial: fire");
    assert_eq!(World::new(&[&yaml]).poll(&issues(&[1])), 1);
}

#[test]
fn an_item_is_not_lost_in_another_event_that_waits() {
    let yaml = ISSUES
        .replace(
            "on:",
            "concurrency: { queue: single }\non:\n  repository_dispatch:",
        )
        .replace("if: item.open\n", "");
    let mut world = World::new(&[&yaml]);
    world.poll("[]");
    world.send("1");
    world.send("2");
    world.poll(&issues(&[]));
    world.end(true);
    assert_eq!(input(&world.steps[0].1)["event"]["type"], "2");
    world.end(true);
    assert_eq!(input(&world.steps[0].1)["item"]["n"], 1);
}

#[test]
fn an_item_over_the_cap_comes_again_later() {
    let yaml = format!("{ISSUES}max-per-hour: 2\n");
    let mut world = World::new(&[&yaml]);
    world.poll("[]");
    world.poll(&issues(&[1, 2, 3]));
    world.end(true);
    world.end(true);
    assert!(world.steps.is_empty());
    assert_eq!(world.poll(&issues(&[1, 2, 3])), 0);
    assert_eq!(world.last("x"), What::Capped);
    world.pass(HOUR);
    assert_eq!(world.poll(&issues(&[1, 2, 3])), 1);
    assert_eq!(input(&world.steps[0].1)["item"]["n"], 3);
}

#[test]
fn an_item_its_condition_refuses_is_not_called_old() {
    let mut world = World::new(&[ISSUES]);
    world.poll("[]");
    world.poll(&issues(&[]));
    assert_eq!(world.last("x"), What::NoMatch { condition: 1 });
}

/// A list of thousands once took 10 s to go through.
#[test]
fn a_long_list_is_gone_through_at_once() {
    let mut world = World::new(&[&ISSUES.replace("if: item.open\n", "if: item.n >= 0\n")]);
    let list: Vec<_> = (0..8000).map(|n| json!({ "n": n })).collect();
    let list = Value::from(list).to_string();
    let begun = std::time::Instant::now();
    world.poll(&list);
    world.poll(&list);
    assert_eq!(world.last("x"), What::NothingNew);
    assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
}

#[test]
fn a_step_reads_the_answer_before_the_one_that_fired() {
    let steps = "  - uses: note\n    with: { text: '${{ prev.text }}' }\n";
    let yaml = RED.replace("  - run: fix\n", steps);
    let mut world = World::new(&[&yaml]);
    world.poll("green");
    world.poll("red");
    let Work::Uses { with, .. } = &world.steps[0].1.0 else {
        panic!("a uses step")
    };
    assert_eq!(with["text"], "green");
}
