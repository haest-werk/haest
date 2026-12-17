# Loops

A loop runs a prompt again and again in the same conversation: on an
interval you name, or self-paced, where the model decides after each run
when the next one comes. It is Claude Code's `/loop`, and its
`ScheduleWakeup` tool takes Claude Code's parameters.

Loops are off by default. The [`loops`](settings.md#loops) setting turns
them on, and the `claude` and `full` profiles have it on.

## Starting one

| You type | What happens |
| --- | --- |
| `/loop 5m check the deploy` | runs now, then every 5 minutes |
| `/loop check the deploy every 20 minutes` | the same, with the interval at the end |
| `/loop keep fixing until the tests pass` | self-paced: runs now, and the model schedules each next run |
| `/loop` | lists the loops |
| `/loop stop loop-2` | ends one loop |
| `/loop stop all` | ends every loop |

`/loop stop` with one word after it always means stopping that loop, and a
mistyped id is an error. With more words it is a prompt like any other:
`/loop stop the server when it idles` starts a loop.

An interval is a number and `s`, `m`, `h` or `d` (`30s`, `5m`, `2h`, `1d`),
first, or `every <number> <unit>` last (`every 5 minutes`). Seconds round up
to whole minutes, and the shortest interval is a minute. `check every PR`
has no interval: "every" has to be followed by a time.

You can also ask in your own words: "loop until the review scores at least
8/10", "keep checking the deploy every 10 minutes". The model loads the
built-in `loop` skill, which tells it how to turn that into a self-paced
loop. It does the first run at once, writes a prompt for the later runs that
names the goal and when to stop, and tells you the cadence and how to stop
it. A skill file of your own named `loop` takes the built-in one's place.

## How a run happens

A run is a turn of its own, with a message that says which loop it is, how
many runs it has had and when it ends, so the model knows the message is the
loop's and not something you just typed.

- **Between turns only.** A run that comes due while a turn is running waits
  for that turn to end. It is never steered into the running turn. A fixed
  loop's time slots missed while it waited are not made up. Claude Code
  fires its jobs only while the session is idle, too.
- **At the prompt.** A run starts by itself while the prompt waits for you,
  as a background subagent's answer does (`wake_on_arrival`).
- **It counts as a turn nobody typed.** It counts against
  [`max_agent_turns`](settings.md#max_agent_turns). Past that cap, the run is
  held for your next message and you are told.
- **Runs do not pile up.** While a fixed loop's run waits unread (held by
  the cap, or behind a turn), the loop's next time slots are skipped, so a
  night of runs comes to one message, not hundreds.
- **`-p` waits.** A print-mode run with a loop scheduled keeps running until
  the loop ends (Ctrl+C stops it).

## Self-paced loops

A self-paced loop has no interval. Each run, the model either calls
`ScheduleWakeup` with a delay (between 60 and 3600 seconds) to run again, or
`ScheduleWakeup` with `stop: true` to end the loop. Stopping is the normal
way a loop that reached its goal ends.

If a turn of the loop ends with neither, haest reminds the model once, in
the same turn. If the turn still ends without either, the loop ends and you
are told. See [How a turn ends](turn-end.md#loops).

A turn that you stop (Esc), that fails, or that runs out of its budget is not
reminded.
The loop then waits unscheduled, and the next turn that ends on its own,
whatever it was about, gets the reminder. `/loop stop` ends it at once.

A model may call `ScheduleWakeup` without `/loop` too, for example to check
back on something later. That starts a self-paced loop. There is one
self-paced loop at a time: a new one replaces the old one, and you are told.

## Limits

- A loop lives 7 days. Its first run due after that is its last, and then
  it ends.
- A conversation holds at most 20 loops.
- Loops live in the running conversation only. Nothing is saved: a resumed
  session has none.
- `/clear` ends every loop and says so.
- With loops off, `/loop` is free: a skill or mod of your own named `loop`
  takes it. With none, `/loop` says loops are off.
- Only the conversation's own agent loops. A subagent has no
  `ScheduleWakeup`.
- The model can end only a self-paced loop. A fixed loop that you started
  ends with `/loop stop`, or after 7 days.

## Not in this version

Claude Code's `CronCreate`, `CronDelete` and `CronList` tools and 5-field
cron expressions (`0 9 * * 1-5`) are planned for a later version (PLAN
D106). Until then the model cannot start or stop a fixed loop, and a loop's
cadence is an interval, never a time of day.
