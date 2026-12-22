use super::*;

fn sent(name: &str, more: &str) -> String {
    format!("name: {name}\non: repository_dispatch\n{more}\nsteps:\n  - run: {name}\n")
}

impl World {
    /// The process dies; another goes on from what was saved, as text.
    pub(super) fn crash(&mut self) {
        self.crash_into([]);
    }

    /// The same, and these are the rules by now.
    fn crash_into<const N: usize>(&mut self, rules: [Rule; N]) {
        let saved = std::mem::take(&mut self.saved);
        let mut next = World::new(&[]);
        next.now = self.now;
        let read = saved.values().map(|saved| {
            let text = serde_json::to_string(saved).unwrap();
            serde_json::from_str(&text).unwrap()
        });
        let (effects, lost) = next.engine.restore(self.now, read, rules, &host());
        assert!(lost.is_empty(), "{lost:?}");
        next.take(effects);
        *self = next;
    }
}

const TWO: &str = "\
name: x
on: repository_dispatch
steps:
  - id: a
    run: a
  - uses: again
  - run: c
    if: always()
";

/// E22.
#[test]
fn a_command_cut_off_is_not_run_twice_and_a_harmless_step_is() {
    let mut world = World::new(&[TWO]);
    world.send("go");
    world.crash();
    let lost = Notice::MayHaveRun {
        steps: vec!["a".into()],
    };
    assert_eq!(world.notices, [lost]);
    assert_eq!(world.going(), ["c"], "the job goes on as after a failure");

    let mut world = World::new(&[TWO]);
    world.send("go");
    world.end(true);
    world.now += MINUTE;
    world.crash();
    assert_eq!(world.going(), ["again"]);
    let since = |world: &World| match &world.saved["x"].state.running[0].steps[1] {
        state::StepState::Running { since, .. } => *since,
        other => panic!("{other:?}"),
    };
    assert_eq!(since(&world), world.now, "it has its whole time again");
    assert!(world.notices.is_empty());
    world.end(true);
    world.end(true);
    assert_eq!(world.conclusions("x"), [Outcome::Success]);
}

#[test]
fn a_restart_forgets_no_level_no_item_and_no_cap() {
    let level = "name: x\non:\n  poll: { run: a, every: 1m }\nif: event.text == 'red'\nsteps:\n  - run: a\n";
    let mut world = World::new(&[level]);
    assert_eq!(world.poll("red"), 1);
    world.end(true);
    world.crash();
    assert_eq!(world.poll("red"), 0, "it fired for this already");

    let capped = "name: x\non: repository_dispatch\nmax-per-hour: 1\nsteps:\n  - run: a\n";
    let mut world = World::new(&[capped]);
    world.send("go");
    world.end(true);
    world.crash();
    world.send("go");
    assert_eq!(world.last("x"), What::Capped);
}

#[test]
fn a_time_that_came_while_nothing_ran_is_run_once() {
    let hourly = "name: x\non: { schedule: { every: 1h } }\nsteps:\n  - run: a\n";
    let mut world = World::new(&[hourly]);
    world.now += 5 * HOUR;
    world.crash();
    let effects = world.engine.tick(world.now);
    world.take(effects);
    assert_eq!(world.going(), ["a"]);
    assert_eq!(world.engine.next_deadline(), Some(world.now + HOUR));
}

/// E23.
#[test]
fn a_run_ends_as_the_rule_it_began_as() {
    let mut world = World::new(&[TWO]);
    world.send("go");
    let changed = TWO.replace("run: c", "run: d");
    let effects = world.engine.add(world.now, rule(&changed));
    world.take(effects);
    world.end(true);
    world.crash();
    world.end(true);
    assert_eq!(world.going(), ["c"]);
    world.end(true);
    world.send("go");
    world.end(true);
    world.end(true);
    assert_eq!(world.going(), ["d"]);
}

#[test]
fn a_rule_added_again_as_it_was_goes_on_as_it_was() {
    let mut world = World::new(&[TWO]);
    world.send("go");
    let same = format!("# a comment\n{TWO}");
    assert!(world.engine.add(world.now, rule(&same)).is_empty());
    assert_eq!(world.engine.status("x").unwrap().running, 1);
    let effects = world.engine.remove(world.now, "x");
    assert!(matches!(effects[..], [Effect::Cancel { .. }]));
}

/// A rule of one group taken away lets the other in.
#[test]
fn a_rule_removed_makes_room() {
    let mut world = World::new(&[&sent("a", "concurrency: g"), &sent("b", "concurrency: g")]);
    world.send("go");
    world.steps.clear();
    let effects = world.engine.remove(world.now, "a");
    world.take(effects);
    assert_eq!(world.going(), ["b"]);
}

#[test]
fn a_new_version_of_a_rule_does_what_waits_and_stays_paused() {
    let mut world = World::new(&[&sent("x", "")]);
    world.send("1");
    world.send("2");
    let effects = world
        .engine
        .add(world.now, rule(&sent("x", "max-chain: 2")));
    world.take(effects);
    assert_eq!(world.engine.status("x").unwrap().waiting, 1);
    let effects = world.engine.pause(world.now, "x");
    world.take(effects);
    let effects = world
        .engine
        .add(world.now, rule(&sent("x", "max-chain: 3")));
    world.take(effects);
    assert!(world.engine.status("x").unwrap().paused);

    // Paused for a condition that could not be read: this is its mending.
    let broken =
        "name: y\non: repository_dispatch\nif: event.client_payload.no\nsteps:\n  - run: a\n";
    let mut world = World::new(&[broken]);
    (0..3).for_each(|_| world.send("1"));
    assert!(world.engine.status("y").unwrap().paused);
    let mended = broken.replace(".no", " == {}");
    let effects = world.engine.add(world.now, rule(&mended));
    world.take(effects);
    world.send("1");
    assert_eq!(world.going(), ["a"]);
}

/// Nothing of the old version starts once there is a new one.
#[test]
fn a_rule_that_changed_while_nothing_ran_comes_back_as_it_is_now() {
    let mut world = World::new(&[&sent("x", "")]);
    world.send("1");
    world.send("2");
    let new = sent("x", "").replace("run: x", "run: new");
    world.crash_into([rule(&new)]);
    assert_eq!(world.going(), ["new"], "what waited is done the new way");
    assert_eq!(world.engine.status("x").unwrap().runs, 2);

    // Nor does a run that was cut off go on, harmless or asked for.
    let mut world = World::new(&[TWO]);
    world.send("1");
    world.end(true);
    assert_eq!(world.going(), ["again"]);
    world.crash_into([rule(&TWO.replace("run: a", "run: z"))]);
    assert!(world.steps.is_empty(), "{:?}", world.going());
    assert_eq!(world.conclusions("x"), [Outcome::Cancelled]);

    let hourly = "name: x\non:\n  schedule: { every: 1h }\n  stop-after: 1d\nsteps:\n  - run: a\n";
    let mut world = World::new(&[hourly]);
    world.now += 48 * HOUR;
    world.crash_into([rule(&hourly.replace("1d", "3d")), rule(&sent("y", ""))]);
    assert!(world.over.is_empty(), "{:?}", world.over);
    assert!(world.engine.status("x").is_some());
    world.send("1");
    assert_eq!(world.going(), ["y"], "one nothing was kept of begins");
}

/// A rule in another group now does not hide its old run from the old one.
#[test]
fn a_run_stays_in_the_group_it_began_in() {
    let mut world = World::new(&[&sent("a", "concurrency: g"), &sent("b", "concurrency: g")]);
    world.send("1");
    let effects = world
        .engine
        .add(world.now, rule(&sent("a", "concurrency: h")));
    world.take(effects);
    assert_eq!(world.going().len(), 1);
}

#[test]
fn rules_of_one_group_come_back_together() {
    let named = |name: &str, step: &str| {
        format!(
            "name: {name}\non:\n  repository_dispatch: {{ types: {name} }}\nconcurrency: g\nsteps:\n  - {step}\n"
        )
    };
    let mut world = World::new(&[&named("a", "run: a"), &named("b", "uses: again")]);
    world.send("b");
    world.send("a");
    world.crash();
    assert_eq!(world.going(), ["again"]);
}

#[test]
fn a_change_that_came_while_nothing_ran_is_seen() {
    let poll = "name: x\non:\n  poll: { run: a, every: 1m }\nsteps:\n  - run: a\n";
    let mut world = World::new(&[poll]);
    world.poll("a");
    world.crash();
    assert_eq!(world.poll("b"), 1);
    assert_eq!(input(&world.steps[0].1)["event"]["text"], "b");
}

#[test]
fn a_command_that_is_done_stays_done() {
    let yaml = "name: x\non:\n  command: { run: c }\n  repository_dispatch:\nsteps:\n  - run: a\n";
    let mut world = World::new(&[yaml]);
    let source = world.listening[0].clone();
    let effects = world.engine.ended(world.now, &source, Ok(0));
    world.take(effects);
    world.crash();
    assert!(world.listening.is_empty());
}

#[test]
fn a_step_told_to_stop_is_not_started_again() {
    let yaml = "name: x\non: repository_dispatch\nsteps:\n  - id: s\n    uses: again\n    background: true\n  - cancel: s\n  - uses: note\n    if: steps.s.outcome != 'x'\n";
    let yaml = yaml.replace("  - uses: note", "  - wait: s\n  - uses: note");
    let mut world = World::new(&[&yaml]);
    world.send("1");
    world.crash();
    assert_eq!(world.going(), ["note"]);
    assert!(world.notices.is_empty(), "{:?}", world.notices);
}

/// The machine's clock was 1000 hours ahead for a while.
#[test]
fn a_clock_set_back_takes_what_was_kept_with_it() {
    let hourly = "name: x\non:\n  schedule: { every: 1h }\n  repository_dispatch:\n  cooldown: 10m\nmax-per-hour: 2\nsteps:\n  - run: a\n";
    let wrong = T0 + 1000 * HOUR;
    for restarted in [false, true] {
        let mut world = World::new(&[]);
        world.now = wrong;
        let effects = world.engine.add(wrong, rule(hourly));
        world.take(effects);
        world.send("1");
        world.end(true);
        world.now = T0;
        if restarted {
            world.crash();
        }
        let effects = world.engine.tick(T0);
        world.take(effects);
        assert_eq!(world.engine.next_deadline(), Some(T0 + HOUR));
        world.send("1");
        assert_eq!(world.last("x"), What::Cooldown);
        world.pass(11 * MINUTE);
        world.send("1");
        assert_eq!(world.steps.len(), 1);
    }
}

#[test]
fn the_end_of_time_is_no_crash() {
    let mut world = World::new(&[&sent("x", "max-per-hour: 1")]);
    world.now = u64::MAX - 5;
    world.send("1");
    world.end(true);
    world.send("2");
}
