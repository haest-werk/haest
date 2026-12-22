use super::*;

impl World {
    /// The process dies; another goes on from what was saved, as text.
    fn crash(&mut self) {
        let saved = std::mem::take(&mut self.saved);
        let mut next = World::new(&[]);
        next.now = self.now;
        for (_, saved) in saved {
            let text = serde_json::to_string(&saved).unwrap();
            let read = serde_json::from_str(&text).unwrap();
            let effects = next.engine.restore(self.now, read, &host()).unwrap();
            next.take(effects);
        }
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
    world.crash();
    assert_eq!(world.going(), ["again"]);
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
    let effects = world.engine.remove("x");
    assert!(matches!(effects[..], [Effect::Cancel { .. }]));
}
