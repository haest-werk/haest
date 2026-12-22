# Loops

A loop runs a prompt again and again in the same conversation: on an
interval you name, on a cron expression, or self-paced, where the model
decides after each run when the next one comes. It is Claude Code's
`/loop`, and its `ScheduleWakeup`, `CronCreate`, `CronDelete` and
`CronList` tools take Claude Code's parameters.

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

## Cron jobs

Ask in your own words ("every weekday at 9, summarize the open PRs",
"remind me at 14:30 to check the deploy") and the model schedules it with
`CronCreate`, on a 5-field cron expression in your local time zone:

| Expression | Runs |
| --- | --- |
| `*/5 * * * *` | every 5 minutes |
| `7 * * * *` | hourly, at minute 7 |
| `3 9 * * 1-5` | weekdays at 09:03 |
| `30 14 28 2 *` with `recurring: false` | once, Feb 28 at 14:30, then it is gone |

The fields are minute, hour, day of month, month and day of week. Each
takes `*`, a number, a range (`1-5`), a list (`1,15`), a step (`*/15`,
`1-30/2`) and month or weekday names (`jan`, `mon`). Sunday is 0 or 7.
When both the day of month and the day of week are given (neither is
`*`), a day that matches either runs, as in Vixie cron. A time that a
daylight-saving change skips is skipped (`30 2 * * *` does not run that
night), and one it repeats runs once, the first time: in the hour the
clock goes back, `*/5 * * * *` does not run again through the repeated
wall-clock times.

A cron job is a loop like the others, with an id such as `loop-3`:
`/loop` lists it and `/loop stop` ends it. `CronList` shows the model every
loop, `/loop`'s included, and `CronDelete` ends one by its id. A new job
makes no run until its first match. A recurring job lives 30 days, as every
loop does; a one-shot job (`recurring: false`) runs once at its next
match and ends.

haest runs a job at its minute. Claude Code moves each recurring job up to
half its period later, so that jobs from many users do not hit the API at
the same instant; haest does not (PLAN D106). The tool's description asks
the model to pick a minute other than :00 and :30 when your request is
approximate, as Claude Code's does.

## Loops that survive a restart

With the [`durable`](settings.md#durable) setting on, every loop (fixed,
self-paced and cron) is kept in the session file as it starts, as each run
changes it, and as it ends. Resuming the session brings each loop back as
it stood, with the same id, and haest tells you which ones go on:

- A fixed, cron or self-paced loop whose run came due while haest was not
  running makes that run once, between turns, right after the resume (or
  after the turn the resume goes on with). Then it goes on at its next
  slot. A night of missed slots is one run, not hundreds. Claude Code does
  the same with a recurring job when it starts again.

  The late run stands for every missed slot. The slots after it are kept,
  so it can land right before the next one. A `*/1 * * * *` job killed at
  11:39:45 and resumed at 11:41:58 missed 11:40 and 11:41. It makes one
  late run at about 11:42:00 and then runs at 11:42, 11:43, and so on.
- A loop whose 30 days ended meanwhile makes its last run, and ends.
- A one-shot job that came due meanwhile is not run. It ends, and the
  model is told to ask you whether to run it now, as Claude Code does with
  a missed one-shot task.
- A self-paced loop that was waiting for the model to schedule its next
  run when haest stopped runs again only when the model calls
  `ScheduleWakeup`; `/loop stop` ends it.

A print-mode resume (`haest -p --resume <id>`) runs none of them and does
not wait for them: they are listed (`/loop`, `CronList`) and can be ended,
and the next resume without `-p` runs them as above. Claude Code's
`-p --resume` runs no job either.

`CronCreate`'s `durable` parameter does not decide this: the `durable`
setting does, the same for every loop, and the tool's answer says which
applies. With `durable` off, a loop lives in the running conversation
only and a resumed session has none, whatever `durable` the model asked
for.

A record is written as the loop changes and not waited for: if haest is
killed right after a run, that run may be made again at the resume.
`/clear` waits for the loops' ends to be written before it moves on.

## Limits

- A loop lives 30 days. Its first run due after that is its last, and then
  it ends. A one-shot cron job ends with its run.
- A conversation holds at most 50 loops, cron jobs included. A resume brings
  back the first 20 a session file keeps and warns about the rest; they stay
  in the file, and a resume after you end some brings them back.
- Without `durable`, loops live in the running conversation only. Nothing
  is saved: a resumed session has none.
- `/clear` ends every loop and says so. With `durable`, a resume of the old
  session brings none of them back either.
- With loops off, `/loop` is free: a skill or mod of your own named `loop`
  takes it. With none, `/loop` says loops are off.
- Only the conversation's own agent loops. A subagent has no
  `ScheduleWakeup` and no Cron tools.
- The model can end any loop with `CronDelete`. Its description says a
  loop you started with `/loop` ends there only when you ask.
- `/loop` itself takes an interval, never a cron expression: ask the model
  for a time of day.
