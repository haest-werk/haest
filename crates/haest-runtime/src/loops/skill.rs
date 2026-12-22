//! The `loop` skill haest offers beside the skill files (with the `loops`
//! setting on): how a request in the person's own words ("loop until the
//! review scores 8/10", "keep checking the deploy") becomes a loop. The
//! harness never reads intent; the model does, from this card in the
//! skill list and `ScheduleWakeup`'s description, and loads the procedure.

use haest_core::skills::{InlineSkill, SkillCard};

/// What the skill list says of it: what it is for, and the words that call for it.
const DESCRIPTION: &str = "Run a prompt again and again: until a goal is met (\"loop until the tests pass\", \"keep going until it scores 8/10\"), on a cadence (\"check the deploy every 10 minutes\", \"keep checking X\"), or checked back on later. Not for a one-off task.";

/// What the model reads when it loads it.
const BODY: &str = "\
Turn the request into a self-paced loop. Only the main conversation can loop; a subagent \
cannot (it has no ScheduleWakeup), so tell the user instead.

1. Read the request for two things: the CADENCE (an interval the user named, such as \
\"every 10 minutes\"; none means you pick it from what you see each run) and the EXIT \
CONDITION (\"until the tests pass\", \"until it scores at least 8/10\"; none means it runs \
until the user stops it or 30 days pass).
2. Do the first run now, in this turn: the work the loop repeats, once.
3. Write the tick prompt, complete on its own, since a later run reads it without this \
conversation's context in mind: the goal, the exit condition, what to report, and \"once \
the condition is met (or it cannot make progress), call ScheduleWakeup with stop: true and \
tell the user\".
4. Before you end the turn, call ScheduleWakeup with that prompt, a `delaySeconds` (the \
user's interval, between 60 and 3600 seconds; for a longer one, tell the user to type \
`/loop <interval> <prompt>`, which runs on a fixed cadence), and a one-line `reason`. When \
the first run already met the exit condition, do not schedule: report it instead.
5. Tell the user in one or two lines: the cadence, the exit condition, and how to stop it \
(`/loop stop <id>`, or ask you to stop). Each later run: keep the reply to one line unless \
something changed or the condition is met.";

/// The `loop` skill.
pub(crate) fn loop_skill() -> InlineSkill {
    let card = SkillCard::new("loop", DESCRIPTION).with_origin("built in");
    InlineSkill::new(card, BODY)
}
