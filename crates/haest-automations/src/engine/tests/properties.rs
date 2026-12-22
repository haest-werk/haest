//! What must hold whatever happens, over random days.

use super::*;

/// The same numbers every run (xorshift), so a failure repeats.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.below(from.len())]
    }

    /// A rule that hears nearly everything.
    fn rule(&mut self, name: &str) -> String {
        let limit = self.pick(&["", "  cooldown: 90s\n", "  settle: 20s\n"]);
        let group = self.pick(&[
            "",
            "concurrency: shared\n",
            "concurrency: { group: shared, queue: max }\n",
            "concurrency: { group: shared, cancel-in-progress: true }\n",
        ]);
        let condition = self.pick(&["", "if: event.count > 0 && event.text != 'b'\n"]);
        let steps = self.pick(&[
            "  - run: a\n",
            "  - uses: dispatch\n    with: { event-type: go }\n  - run: a\n",
            "  - parallel:\n      - run: a\n      - uses: again\n  - run: c\n    if: always()\n",
            "  - id: s\n    run: a\n    background: true\n  - run: b\n    timeout-minutes: 1\n  - cancel: s\n",
        ]);
        format!(
            "name: {name}\non:\n  poll: {{ run: p, every: 30s }}\n  schedule: {{ every: 7m }}\n  repository_dispatch:\n  workflow_run: {{ workflows: [a, b, c] }}\n{limit}{condition}{group}max-per-hour: {CAP}\nmax-chain: 2\nsteps:\n{steps}"
        )
    }
}

const CAP: usize = 6;

#[test]
fn it_holds_whatever_happens() {
    let mut fired = 0;
    for seed in 1..=60u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let rules = ["a", "b", "c"].map(|name| random.rule(name));
        let mut world = World::new(&[&rules[0], &rules[1], &rules[2]]);
        let mut begun: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for _ in 0..300 {
            let runs =
                |world: &World| ["a", "b", "c"].map(|r| world.engine.status(r).unwrap().last_fired);
            let before = runs(&world);
            match random.below(12) {
                0..4 => world.pass(1 + random.below(90) as u64 * SECOND),
                4..7 if !world.polls.is_empty() => {
                    let at = random.below(world.polls.len());
                    let source = world.polls.remove(at);
                    let answer = Answer::new(0, random.pick(&["a", "b", "c"]), "");
                    let effects = world.engine.polled(world.now, &source, Ok(answer));
                    world.take(effects);
                }
                7..10 if !world.steps.is_empty() => {
                    let at = random.below(world.steps.len());
                    let (step, _) = world.steps[at].clone();
                    world.end_step(&step, random.below(4) > 0);
                }
                10 => world.send("go"),
                11 if random.below(10) == 0 => {
                    let before = world.engine.rules.values().map(|a| a.state.clone());
                    let mut before: Vec<_> = before.collect();
                    for state in &mut before {
                        state.waiting.iter_mut().for_each(|e| e.fresh = false);
                    }
                    let kept: Vec<_> = world.saved.values().map(|s| s.state.clone()).collect();
                    for (now, kept) in before.iter().zip(&kept) {
                        // `last` has the time of an answer that says what the
                        // one before said, too.
                        assert_eq!(now.running.len(), kept.running.len());
                        assert_eq!(
                            (&now.waiting, &now.settling),
                            (&kept.waiting, &kept.settling)
                        );
                        assert_eq!((&now.fired, now.runs), (&kept.fired, kept.runs));
                        for (now, kept) in now.sources.iter().zip(&kept.sources) {
                            assert_eq!((now.level, now.since), (kept.level, kept.since));
                            assert_eq!(now.digest, kept.digest);
                            assert_eq!(now.next, kept.next);
                        }
                    }
                }
                _ => {}
            }
            for (at, name) in ["a", "b", "c"].iter().enumerate() {
                let armed = &world.engine.rules[*name];
                let last = armed.state.last_fired;
                if last != before[at] {
                    begun.entry(name.to_string()).or_default().extend(last);
                }
                assert!(armed.state.fired.len() <= CAP, "over its cap");
                for run in &armed.state.running {
                    let own = run.event.chain.iter().filter(|r| r == name).count();
                    assert!(own < 2, "deeper than its chain may go");
                }
            }
            // One run at a time in a group.
            let shared = (world.engine.rules.values())
                .filter(|armed| armed.rule.concurrency.group == "shared")
                .map(|armed| armed.state.running.len());
            assert!(shared.sum::<usize>() <= 1);
        }
        fired += begun.values().map(Vec::len).sum::<usize>();
        // Nothing hangs: with its steps ended, every run ends.
        for _ in 0..2000 {
            match world.steps.first().cloned() {
                Some((step, _)) => world.end_step(&step, true),
                None => break,
            }
        }
        for armed in world.engine.rules.values() {
            assert!(armed.state.running.is_empty(), "seed {seed}");
            assert!(armed.state.waiting.is_empty(), "seed {seed}");
        }
    }
    assert!(fired > 500, "the test hardly tested: {fired}");
}
