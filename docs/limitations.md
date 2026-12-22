# Limitations

haest leaves these cases alone on purpose: handling each would cost more
code than the case is worth. Where a file is at stake, the line says what
still keeps it safe.

The sandbox and its apply:

- On a disk that reads two names as one (macOS's default ignores case and
  Unicode form; so do exFAT, FAT, Linux vfat and case-folding directories),
  a rename by case or Unicode form alone (`mv README.md readme.md`), or a
  new file beside one the disk reads as the same name, is held as a
  conflict when applied. Nothing is overwritten; rename it on disk. The
  change list does not ask the disk, so it shows such a change as no
  conflict until an apply skips it.
- A swap through a temporary name (`mv a t && mv b a && mv t b`) is applied
  in path order. If the disk refuses its second write, the first has
  already gone over its file; that file's old text is then only in the
  sandbox, which keeps the change listed.
- A 0700 directory the sandbox changed something under before moving or
  copying it (`echo x > certs/new && mv certs keys`) lands at the umask's
  mode (0755). A moved or copied file keeps its mode.
- A save that lands between the apply's last look at a file and its
  replace is lost. The window is the time it takes to write that one file;
  Edit and Write in the real workspace have the same window.
- Writing over a file (the apply, and Edit and Write in the real
  workspace) renames a new file onto it. The new file keeps the mode,
  owner and group, not extended attributes or ACLs, and whatever holds the
  old file keeps the old one: a process that has it open (a log a server
  appends to, `tail -f`), an inotify watch, a container it is bind-mounted
  into on its own. A file whose owner or group the run may not give
  (another user's, a group the run is not in), or whose mode the disk does
  not keep, is not written: the write fails and the file stays as it was.
- A file with a second name (a hard link), a symlink, a FIFO or a device
  is written in place, so a full disk can cut it short; the write says so.
  Where the sandbox deletes one name of a hard-linked file and edits
  another (`rm a && echo y >> b`), the edit changes the deleted name too,
  so that delete is held as a conflict. Nothing is removed.
- A file written over by a rename survives a kill (the old file or the
  whole new one stays), but is not synced before the rename: after a power cut, a disk that does
  not flush data ahead of a rename (XFS) can hold an empty file.
- The overlay lives in the process: edits not applied before it exits are
  gone, and a resumed session starts from a clean overlay.

Sessions:

- Only the real disk locks a session file (`flock`). Over `MemFs`, or a
  host `Fs` without `try_lock`, two runs resumed on one session both write
  it.
- Durable turns (the `durable` setting, `--durable`) are EXPERIMENTAL: they
  work and are tested, but need more use before you rely on them. They
  need `-w real` (`workspace = real`): the sandbox keeps its edits in
  memory, so a resumed turn would not find them, and haest refuses to
  start with it. The human's interrupt (Esc, Ctrl+C at a terminal) ends
  a turn: a resume does not go on with it. A SIGINT to a haest whose
  stdin is not a terminal (`-p` in CI, `timeout -s INT`, a parent over
  `--stdio`) comes from a supervisor: it suspends the turn, as a kill
  stops it, and a resume goes on with it. After a suspend no turn starts
  on its own (on a background answer, a job's end): what came waits for
  the resume, and `-p` exits once the turn has stopped. A turn you start
  after a suspend (over `--stdio`) starts after it, as after an error:
  the suspended turn is not gone on with. A
  `parallel` or `pipeline` flow is not durable: a resumed turn answers a
  call of one a stop cut off as interrupted. A tool result still queued for the session file when the
  process is killed is lost, and its call is answered as interrupted on
  resume (it ran once, never twice). Written means handed to the file
  system: a kill keeps it, a power cut may not. A shell command still
  running in the foreground at a kill runs on (it has its own process
  group, and nothing is left to stop it): the resumed turn answers its
  call as interrupted, may or may not have run, while it may still be
  running. A background job is another matter (below).
- A durable turn can wait (EXPERIMENTAL): with the `durable` setting on,
  main has the Wait tool, which waits until a time (`seconds`, `until`)
  and/or for an event (`event`), with a `reason`. The turn ends waiting
  (`StopReason::Waiting`), the session file keeps the wait, and the turn
  goes on where it stopped when its time comes, when its event is sent
  (`Runtime::wake`, the wire's `control` verb `wake` from a `command`
  peer, `haest ctl wake <id> <event> [payload]`, or
  `haest --resume <id> --durable -w real --wake '<event>=<payload>'`; the
  payload, at most 16 KiB of JSON, lands whole in the model's context,
  so send a path or a link to more), or early when a message comes in.
  An event sent while a turn runs is refused at once, not kept: the
  wire's reply has `"code": "retry_later"`, and `haest ctl wake` exits 75
  (send it again once the turn waits); any other refusal exits 1.
  Over `--stdio` and in a haest-session host it goes on by itself, and
  at the REPL too while its prompt gives way (`wake_on_arrival = auto`);
  with `off` the REPL says the wait is over and goes on when you press
  Enter at its prompt (the prompt holds the conversation while it is
  up). A restart arms the wait again, and one whose time passed while
  nothing ran goes on at once. `-p` does not wait: it exits with code 75
  and says how to go on. The timer lives in the process (`TimerWaker`, a
  `run::Waker` a host may replace): nothing wakes a conversation while no
  haest runs it, and after the clock steps or the machine sleeps a ring
  may come up to a minute late. Wait is offered to
  main only, never to a subagent. A schedule (cron) is a loop
  (docs/loop.md), kept in the session file under `durable` and timed by
  the session's idle tick, not by the waker: it fires only while a
  haest runs the conversation, and a resume makes a run it missed once.
- A durable turn's background jobs (EXPERIMENTAL) outlive haest: with the
  `durable` setting on, Bash's `run_in_background` starts the job with its
  output going to a file beside the session file (`<id>.d/jobs/`), not a
  pipe, and records it (its pid and the time the system says that process
  started) before the model hears it started. A resume takes the jobs on
  again: one still running is watched again (TaskStop kills it, its end
  reaches the model with the end of what it printed, so a Wait for it
  hears it); one that ended meanwhile is reported
  to the model with its exit code and the end of its output; one whose
  end is not known (gone with no exit code: killed from outside, the
  machine went down) is reported as not known. A pid the system has given
  another process since is never taken for the job, and never signalled.
  When haest stops after a turn that ended (an answer, a cap, the human's
  interrupt), the turn's jobs are killed, as without durable turns; when
  the turn is not over (a supervisor's SIGINT suspended it, it failed, or
  it waits), they run on for the resume, and haest says how many it left
  running. A job nothing holds kills itself after an hour (its lease), so
  a session not resumed by then finds it `killed when its lease ran out`.
- Durable background jobs, as built: macOS and Linux only (elsewhere a
  job runs on pipes, and dies with haest). A job's end counts as told
  once main took its notice in (or a host read the ended job with take):
  a haest stopped before that tells it again at the resume, so a kill
  right after main took it in, before the note landed, may tell it twice.
  A read is noted without waiting for the disk, so one lost to a kill
  shows its output again. The model reads the last 1 MB of the output at
  most: a job that prints faster than haest reads is skipped ahead, and
  the notice says how much was missed. The output file is cut back once
  it passes 64 MB, starting with a line that says so; it is checked each
  second, so a job printing hundreds of MB a second overshoots by that
  much, and a cut that comes after the model's last read and before a
  stop, once the file grew past that read again, makes the resume start
  from that offset of the new file. A job haest killed (TaskStop, or the
  end of its turn) leaves no files. An ended job's other files stay until
  the model has read all it printed (when its notice showed all of it:
  once main took the notice in), or 16 newer jobs have ended, cut down to
  the last 1 MB the model has not read; a session never resumed leaves
  them in its dir. A job is taken on only by a resume of its own session
  (one started before `/clear` stays with the old one). A job ends when
  its command does, and what it left running in its group (`server &`) is
  killed with it, a second later at most. A TERM, HUP, INT, QUIT, USR1,
  USR2, PIPE or ALRM sent to the job's group is the command's to answer:
  the job's wrapper outlives it. Any other signal sent to the group (KILL,
  or one not named here) can end the wrapper with the command: a command
  that outlives it then runs on with no lease and no cap, gets SIGPIPE at
  its next print (nothing writes its output any more), and its end is not
  known. Each job runs under one wrapper process beside its command
  (`haest --job-wrapper`; a host that embeds haest names its own, and one
  that names none detaches no job, so its durable jobs run on pipes and
  die with it). Once the command runs, the wrapper starts no process, so a
  full process table does not stop its lease or its cap. A wrapper that
  cannot start its watchdog thread does not run the command, and one that
  refuses its arguments (an older or newer haest's it cannot read) runs
  nothing: either job ends `exited with code 126`, its output saying why.
  A watchdog that fails (a panic) ends its job as killed (code 137), its
  output saying why. The watchdog is a thread of the wrapper, so a wrapper
  killed for good (`kill -9`, the OOM killer) takes the lease and the cap
  with it. On Linux the command dies with it (the kernel's parent-death
  signal), but what the command started does not: that runs on with no
  lease and no cap until it prints (SIGPIPE) or ends. On macOS, which has
  no parent-death signal, the command itself runs on so. A job found at
  the binary's path by a haest older than the job wrapper (a downgrade
  while it ran) is refused by it (exit 2) and its end is not known. The
  wrapper's own SIGKILL of its group, at the job's end, is one kill on
  macOS: a member forking at that moment can escape it. A job whose
  wrapper ended before haest looked at it (it ran and exited within
  microseconds of its start) is
  reported as not started (not seen in 640 starts). A haest killed between
  a job's start and its record of the process leaves a job that runs on
  until its lease, reported as not known. A pid the system hands to
  another process between haest's check and its signal (a window of
  microseconds) is beyond what signalling by pid can rule out.
- Durable jobs a subagent starts, as built: its job's end goes to that
  subagent while it runs, and counts as told once it is steered in, not
  once the subagent took it in: a haest killed between the two never tells
  it. A job taken on at a resume tells main, not the subagent that started
  it. A Monitor is never recorded and never detached: it dies with haest,
  and the resumed model is not told it stopped.
- A durable turn's subagents (EXPERIMENTAL) go on after a stop: with the
  `durable` setting on, each subagent keeps its own run in a file beside
  the session file (`<id>.d/runs/<n>%2F<name>.jsonl`, its turn's number
  and its name), and its Agent call records it before it runs. A resume
  goes on with it under the same name: a model call whose answer landed
  is not paid again, a tool call whose result landed does not run again,
  and a call a stop cut off is answered as any durable turn's is
  (interrupted, unless its tool can run again or look up what happened). A
  foreground subagent goes on when its Agent call does, in the resumed
  turn; one whose run had ended answers how it ended, no model asked. A
  background one is taken on as the session opens (haest says so), and
  its answer reaches main once: it counts as handed over when main (or
  the subagent that started it) reads it, so a turn suspended before that
  gets it again at the resume. What reached a subagent that it had not
  read when it was suspended (a SendMessage, an answer of a background
  subagent it started), background or foreground, is recorded with the
  suspend and read first when it goes on; a kill records nothing, so what
  a subagent had not read then is lost. An answer for a foreground
  subagent that is not back yet waits for it, until the resumed turn is
  over (then main gets it); one whose Agent call had its answer before
  the stop does not come back, so an answer for it goes to main at once.
  SendMessage and TaskStop reach a subagent that went on, and a new
  subagent never gets the name of one from before the stop. When haest
  stops after a turn that ended, its subagents are stopped for good (none
  comes back at a resume, its answer read or not); when the turn is not
  over, they are suspended (haest says how many) and go on at the resume.
  Either way haest waits for them, 3 s at most, so each one's run records
  where it stopped (those `-p` stopped at a Ctrl+C between turns too,
  counted in "Stopped N subagents"); the second Ctrl+C in a turn does the
  same and exits without waiting. With durable turns off haest stops them and waits for none, as
  it always did. A subagent's background jobs survive as main's do.
- A subagent's own worktree (`isolation: "worktree"`), as built: it is a
  place to work, not a sandbox, and a command can still reach the rest of
  the disk. It starts from the last commit, so what you have not committed
  is not in it, nor is what git ignores (`node_modules`, `.env`), and the
  instruction files it is given are those of your own checkout. A file git
  ignores does not count as a change, and goes with a worktree that is
  removed. One with a job still running in it is kept, and cleared up after
  the job; a job another conversation detached there is not known of. After
  a kill, one nobody changed is cleared up when the next one is made in that
  repository, on a file system with file locks. In a repository with
  submodules git may refuse to remove one that has them checked out: it is
  kept, and the answer says so.
- Durable subagents, as built: a background answer is noted handed over
  as its starter reads it, without waiting for the disk, so a kill right
  after may hand it over again at the resume. A SendMessage to main
  queued when its turn is suspended is not kept; a background answer is,
  and so is a job's end (it is told again). A foreground subagent
  whose turn the human interrupted keeps an unfinished run nothing goes on
  with (its call already has the answer it had so far). A subagent that
  goes on takes its seat again without the caps' check (it counted when it
  started), its time is not fitted again, and its spend hold takes what
  still fits of its budget. A foreground subagent that goes on with no
  `model` in its call runs on `subagent_model` when that is set, else on
  main's model of now; a background one on the
  model it started on. A host that runs a subagent on deps of its own
  (`MemberRun::deps`) makes it durable only when those deps have a run
  store. A subagent's own subagents (`max_agent_depth` above 1) take the
  same path; one test covers a foreground subagent's background one. A
  foreground subagent of a background one at a suspend, and a session file
  renamed by hand (its subagents' runs then go into the file itself), are
  untested. A subagent that read what was kept for it and is killed
  before its next suspend reads it again at the following resume. A
  background answer that reaches a foreground subagent after it finished
  goes into that subagent's answer, unread, and does not count as handed
  over: a later suspend and resume gives it to main again. At depth 3 or
  more, or after a kill with no turn left open, an answer for a foreground
  subagent of a background one that goes on can reach main before that
  subagent is back. When a host's `start_member` refuses a subagent that
  goes on, the answers that waited for it are dropped with it, and noted
  handed over at the next quit. An answer that waits for a foreground
  subagent not back yet does not end main's Wait early. The second Ctrl+C
  at a terminal notes main's background subagents done with in the
  session file before it exits; a note for one a subagent started may not
  land, so a resume may take that one on again. When the session's records cannot be read
  at a resume (haest warns), no old name is remembered. After `/clear` the old session's
  subagents run on and keep their runs in the old session's dir; a resume
  of the old session in another haest while they run has two writers on
  those files. A run file is never removed, as the session file is not.
- Resuming a subagent that ended (`subagent_resumes`): its history is kept
  in memory and, in a session haest runs (the runtime), on disk too, in
  `<session id>.d/agents/` beside the session file (`<name>.<n>.json` its
  history after its `n`th resume, `<name>.meta.json` what its next turn is
  told, which names `n`; 0600 files in a 0700 dir, written at the end of
  each of its turns: the meta last, then the older histories go. Never
  removed otherwise, as the session file is not). A resume of the session
  (`haest --resume`) brings them back: a message from main resumes one on
  its whole history. After `/clear` (one still running then included,
  resumed or not) a message to one is refused like one to any finished
  subagent: the fresh conversation keeps none. A subagent that went on after
  a stop (durable) is kept again when it ends, but one suspended to go on
  later has no copy on disk: its durable run is its one owner. A resumed turn is
  not a durable run, whatever `durable` says: a stop loses it, its answer
  included, and a resume of the session does not go on with it. A history
  that cannot be written is logged and the subagent is kept in memory only;
  one that cannot be read back when it is resumed is told to main, and stays
  resumable. At most 32 subagents hold their whole history in memory at
  once: one more pushes the oldest out to its file on disk and it is read
  back when it is resumed (a host with no sidechains lets it go instead, and a
  message to it is refused as let go). A subagent resumed as often as it may
  be keeps its meta only, so after a restart a message to it says its resumes
  are used up. Only main resumes one (the person's
  message counts as main's); another subagent's message to it is refused,
  telling it to ask main. A resume whose host start refuses it
  (`start_member`) stays kept and main is told why, as a background
  answer. A typed subagent (`schema`) is never kept: a resume runs in the
  background, where a typed answer has nowhere to go.
- Waits, as built: an event sent before the turn waits is refused
  (`WakeError::NotWaiting`; over a session, "send it again once the turn
  waits"), not kept for it. Events carry no id: a second send of one the
  turn already took, before it went on, is refused (`WakeError::Woken`),
  and one sent after it went on wakes a later Wait for the same event
  name. `until` is read by haest-durable's own small RFC 3339 reader: a
  day past its month's end rolls over (`2026-02-31` is March 3) and an
  offset is taken as written. A Wait cut off before its record
  landed is answered as interrupted, as any call with side effects is.
  ACP has no waiting stop: a turn that waits ends there as `end_turn`. A
  keep-warm ping answers the open Wait as interrupted, in the ping's
  request only (the history keeps it open). `Runtime::wake` says
  `WakeError::Record` when the wake is known not to be in the file
  (it could not be written, or the file does not show it after); a
  record that landed whole is taken when the file shows it, even
  when its write reported failure. A file that cannot be read before
  the write is `WakeError::Read`: nothing was written, and the event
  can be sent again. When the write reported failure and the file
  cannot be read to tell, the wake is refused as unknown
  (`WakeError::Unknown`). Sending it again is safe: while the file
  cannot be read nothing is written (`WakeError::Read`), and once it
  reads, a wake that landed is answered as woken (`WakeError::Woken`).
  If such a wake did land and the process restarts first, the resumed
  turn answers the Wait from the file with what woke it (the event and
  its payload, or that a message came). A host's own waker that rings
  early prints "The wait is over" on each early ring.
- Durable runs, as built: a run whose input never landed (killed right
  after its `run` record) that plain turns then went past (durable turns
  off for a while) reads as a turn that stopped part way, the plain
  turns' messages as its own: a resume with durable turns on goes on with
  it.
- Control sockets too deep for a socket's path go in
  `/tmp/haest-<uid>`, the uid of the control dir's owner: a haest run as
  root on a user's dir creates it root-owned, and that user's own haest
  then refuses it until it is removed. A fallback socket a crash left
  there is never cleared, and a reader (`haest ctl list`) creates the
  dir when it is missing.
- EXPERIMENTAL: a durable run replays a Code program only when every
  call it had made was a read or a subagent's. A program records its
  inner calls as it goes (one with side effects before it starts, every
  one when it ends: its tool, its inputs' names and its input's hash,
  never a value; the hash is of the input's JSON with its keys sorted,
  and is not salted: an input that is easy to guess can be guessed from
  it). A Code call that a stop cut off (a kill, or a suspended turn) runs
  again from the start when its program may call only read-only tools, or
  when each call on record was a read, or ran beside the others and is
  one its tool can answer, go on with or run again (Agent, TaskStop): a
  subagent that finished answers from its record with no model call, and
  one cut off goes on from its own run. Anything else is not run again,
  so no inner call runs twice: a program that wrote a file or ran a
  command, and one that sent a message (SendMessage is never sent again).
  The resumed run answers that Code call with a list, the calls that
  finished (ok or failed) and the ones that started and may have run, and
  says the program did not finish. (At a suspend such a program is
  answered there and then instead, with what it printed and
  `[stopped: interrupted]`: the Code call asks of its records what a
  resume would, and stays open only for a program that will run again.)
  A call that ended only after the stop reads as one that may have run,
  whatever it answered. The calls it made stay done: a file it
  wrote stays written, a command it ran stays run. A read's end is not
  waited for, so a kill can leave a read that finished off the list. A
  program that finished, cut off before its result landed, is answered as
  one that did not finish: the records cannot tell the two apart (its
  list is right either way).
- EXPERIMENTAL: a replayed program need not make its calls in the same
  order. A call that runs beside the others (a subagent's) is matched by
  its tool and its input's hash among the calls on record not yet
  matched: one on record is the same call, one on no record is a new
  call, and two with the same tool and input are interchangeable. A read
  just runs again, and may answer differently than before. So a program
  that goes another way (an input worked out from `Date.now()`,
  `Math.random()` or a file that changed since) does not stop: it makes
  new calls, and the calls on record it did not make again are named on
  a `[resumed: ...]` line after the fence (tool, inputs' names, and ok,
  failed or may have run). Their work is paid for, done or (for one cut
  off) half done, and the program never saw it. A replay that is itself
  stopped has no such line. Only a call with side effects that does not run
  beside the others (a write, a shell command) is held to its place: made
  before the program has made again every call with side effects on
  record, the program stops there, and its call is answered as above,
  saying it ran again from the start.
- EXPERIMENTAL: each replay adds records, a start and an end for every
  call it goes on with and an end for every call it answers (at most 2
  for each of a run's 300 calls), and nothing trims them: a session
  resumed many times while one program is cut off grows by that much each
  time.
- EXPERIMENTAL: a stop that is final for a program (its deadline,
  StopCode, a replay that stopped, a quit after its turn ended) stops the
  durable subagents it has running, and no resume waits for them. A
  suspend, or a kill, of a program that is then not run again (it wrote,
  or sent a message) leaves the subagents it had running with their runs
  unfinished, and nothing goes on with them. So does the human's
  interrupt of a program: it may be a suspend, so the subagents are
  suspended, and the Code call is answered. And so does a replay that
  never makes a cut-off call again (it went another way): the call is
  named on the `[resumed: ...]` line, and its subagent is neither gone on
  with nor stopped. Such a subagent's name stays taken, and its run stays
  unfinished in the session file.
- EXPERIMENTAL: a program stopped (a kill, a suspend) in the moment
  between Code's record of a subagent call's start and the subagent's own
  first record is not replayed: that call may have run and has nothing of
  its own on record to go on from, so the whole program is answered
  instead (from its records after a kill, where it was stopped at a
  suspend). The window is one subagent's start-up.
- EXPERIMENTAL: on a replay, a recorded call that ended failed and wrote
  no record of its own runs again as a new call: haest takes it for one
  refused before it started anything (a subagent over the cap). That
  holds for Agent, which is on record before its subagent starts. A
  host's own tool that says `runs_together`, keeps no records and failed
  part way is run again too. To have such a call reported instead, the
  tool records before its work starts (`ToolContext::record`): with a
  record of its own, what `Tool::on_resume_call` says holds.
- Read-only is the tool's own word: a built-in's, an MCP server's
  `readOnlyHint`, a mod's flag. A cut-off call to a read-only tool runs
  again on resume, and so does a Code program that may call only
  read-only tools: a tool that says it only reads and writes may write
  twice.
- A durable turn that stopped before it left a call open (in a model
  call, or on an error), with turns outside any run after it (the
  `durable` setting off for a while), is still the turn a resume goes on
  with, from the last message those turns left. One that stopped with a
  call open is not (those turns went past it).
- Every durable turn's start reads and parses the whole session file: a
  very long conversation pays for that on each turn.
- `JsonlSessionFile::load` ends a torn last line (a write a crash cut
  off) before the next record. A host that opens `DurableSession` over a
  file it did not load so must do it itself, or the first record after
  is lost with the torn line.
- A tool call's id is its own among the calls the agent has had since it
  was built: a resumed conversation knows the ids of the history it was
  handed, not of the calls a compaction summarised away or a rewind
  dropped before. A call after the resume can get such an id; the session
  file then holds two calls under it, which a resume reads apart (by
  place, and a rewound one not at all), and an editor that loads the
  session is told only the kept history.
- Over ACP, a call the editor was told of that never ran ends failed when
  its turn ends: one whose answer failed, and one whose result was lost
  in a gap in the stream, which may have run.

Code a host plugs in is trusted to keep its contract; haest does not
guard against it:

- A panic in a host's backend, line source or line sink ends a transport
  connection at once and reaches the host. The peer sees the connection
  close with no reply to that request, and catches up with
  `events {after}` when it connects again.
- A `JobEvents` handler must not panic. One that panics on a job's output
  loses the rest of that output and the job is reported ended with exit
  code -1; the job table stays right, so a host's take and TaskStop still
  read it.
- A `Threshold`'s `Drop` must not panic: it can run while the agent holds
  its threshold list, and every later turn of that agent would panic too.
  No conversation data is lost.
- `LineSink::keepalive` must wait for a reason to send. One that returns
  at once takes the writer over and the connection hangs; nothing is lost
  or half sent.

Tool results:

- A Rust mod's `tool.after` that swaps only the text
  (`ToolOutput { content, ..out }`) takes the data (`structured`) out with
  it, but not the transcript's `result`, which the mod must change itself.
  `result` goes to the host and `--json`, never to the model or a Code
  program.
- A Code program's Read and Grep are held to "4 MiB", counted in
  characters, not bytes: text outside ASCII can be up to four times that
  in memory.
- A program's Grep whose first line alone is over that size shows no
  match: `matches: []` with `truncated: true`. Narrow the pattern or the
  path.

The Code tool:

- What a wrong call is told is judged from the top of the tool's schema
  only, and leniently where the schema is hard to read: an `anyOf` that
  only adds constraints, a `required` stated inside an `allOf` or `oneOf`,
  `patternProperties`, and a field past 64 schemas of alternatives are
  left to the tool.
- A dotted call of a tool whose name is no identifier gets its hint only
  when the program wrote the name whole and the word the engine tripped
  on is not a JavaScript keyword or a global that exists.
- A signature has no cap on one `enum`: a very long one is moved out of
  the tool list by its budget (`+N more`), but `describe()` and the
  `Expected:` line of a refusal carry it whole.
- `describe()` renders on the engine's thread, outside the engine's memory
  cap: a schema nested as deep as the rendering goes (2,000 schemas a
  tool) relies on that thread's 8 MB stack, and a `describe()` of very
  many names builds its whole answer before the cap sees it.
- A host's own tool whose name holds a newline can put a line of its own
  among haest's lines after the fence. An MCP server cannot: its tools'
  names are held to letters, digits, `_` and `-`.
- A program's subagents (`code_tools` naming `Agent`) run side by side on
  one workspace: two that write the same file race, and nothing locks a
  file between them. How many run at once is the `subagents` caps' (a call
  over `max_concurrent` throws at once in the program).
- A program that waits on its subagents holds one of the process's 4
  JavaScript engines for as long as it waits, and a subagent's own program
  needs another. A host that runs many conversations with such programs
  in one process, or nested programs (a subagent's Code calling Agent,
  which the default `max_agent_depth` of 2 allows), should expect a
  further program to find no engine free: it waits up to its own deadline
  (the wait counts against it), then fails, saying why. Nested programs on
  the same deadline end at the outer program's, which comes first, so the
  wait frees nothing sooner there; an inner program with a shorter
  `timeout` fails sooner.
- A program's Agent `schema` is checked for types, `enum`, `const`,
  `required`, `properties`, `additionalProperties`, `items`, a local
  `$ref` and `anyOf`/`oneOf`/`allOf` (a `oneOf` is not held to exactly
  one). String formats and patterns, lengths, counts, ranges, `not`,
  `if`/`then` and `patternProperties` are not checked, and pass; beside
  `patternProperties`, neither is `additionalProperties`, since a field may
  be one a pattern names. A `type` JSON Schema does not have (`int`,
  `OBJECT`), at any depth or where a local `$ref` points, is refused
  before the subagent starts, by the hub, whoever spawns. A very large
  answer is checked up to its first 65,536 schemas (an item of three
  fields takes four; a schema's `enum`, `required` or `type` list counts
  one more for every 64 names in it), and a deeply nested one up to 256
  schemas checked inside each other (a level of a recursive tree takes
  about three); the rest passes. A value not in a long `enum` is told its first
  8 members and how many more there are. The value is the whole answer,
  else what its last fence holds (of any language), else the value the
  fence or the answer starts with. A fence or an answer that starts with
  `{` or `[` is read as JSON from there: one that breaks (a bracketed
  word at the start too) is told the parser's words, and is not searched
  for a value inside it. Only an answer that is prose around a value is
  searched: the first JSON value in it from a `{` or `[` (one that starts
  no JSON is passed over, up to 64), so in prose a value that breaks may
  be passed over for a value inside it. A subagent is told what is wrong at most twice (a host's
  `AgentToolOptions::with_schema_retries` changes it); each try is one
  more model call of its turn, under its caps. A host's own
  `AgentDirectory` gets the schema in `SpawnInput::schema` and must hand
  the value back in `SpawnOutcome::value`, or the call fails.
- A program in the background (`code_background`) runs in main's Code
  only, at most 2 at once, each holding one of the 4 JavaScript engines
  the process has until it ends. What it printed comes back as text:
  pictures it put up with `see()` do not reach the model. Its own tools'
  spend goes on the conversation's spend when it ends, not as each call
  answers, so the conversation's USD cap sees it late. Its inner calls
  show no rows of their own. Its result arrives in Claude Code's
  `<task-notification>` block; one that hit its deadline or threw says
  `did not finish` (status `killed`) or `failed` (status `failed`), not
  `finished` (`completed`). EXPERIMENTAL, with
  durable turns: one cut off when haest stopped runs again from the start
  at the resume, as a cut-off foreground program does (above): a program
  that is not run again so has what its records say arrive as its result.
  One that had ended, its result not yet read by the model, has that
  result handed on again and is not run. One stopped for good (StopCode,
  the end of the conversation after its turn ended) is not taken on. A
  program taken on sees the tools known when the session opens: an MCP
  server that connects later is missing from it (a call to its tool on
  record means the program is not run again; a new call to it throws as
  unknown). A session resumed with `code_background` or `durable` off
  takes none on, and says which it leaves; a later resume with both on
  still takes them on.
- A program cut off (its deadline, an interrupt) with subagents still
  running stops them and waits up to 2 seconds for them to end, so what
  they spent is on the Code call and the turn's total. One that takes
  longer to stop is left behind: its spend is on the conversation's
  ledger only. The answers of the subagents that had finished are lost
  with the program's `return` unless it printed them: a long fan-out
  should `console.log` each batch.

The answer drawn as markdown at a terminal (`markdown = auto`):

- A table, a paragraph or a quote shows once it ends, and until then is
  read again at each new line, so its cost grows with the square of its
  length: a 1000-row table streamed a row at a time takes about 0.1 s in
  all (a release build). A list and a code block are read once.
- Each block is drawn on its own, so a link by reference (`[text][name]`)
  shows as written and its `[name]: url` line shows dimmed where it is.
  Both in one quote or one list resolve.
- Code is coloured a line at a time from the lines before it, never from
  the lines after, as each line shows when it comes. A line longer than
  16 KiB (a minified file) is drawn plain, and the rest of its block too.

Tool calls drawn as blocks at a terminal:

- A light terminal gets the diff's dark shades under `theme = "ansi"`
  when it answers no OSC 11 and sets no `COLORFGBG`, or when haest does
  not query it: under GNU screen, through a pipe (on stdout, or on stdin
  not yet read to its end), or with keys typed ahead. On such a terminal,
  light or dark, a code block in the answer gets no shade of its own: its
  code is colored on the terminal's background, where a shade for the
  wrong side would be a slab across the answer. A theme with a background
  of its own picks shades on its own side, a code block's too.
- Edit and Write draw no diff past 64 KB of diff, or for a write over a
  file over 1 MB; the block then shows what the model read.
- `/expand` and Ctrl+O show the last output a block cut, not an earlier
  one.

Themes:

- haest never paints the terminal's background, so a theme reads as meant
  only on a background like its own: GitHub's dark text on a black
  terminal is hard to read. Pick one near your terminal's background.
- A theme's roles come from its own text colors by hue: one with no red
  among them shows a failed call in the terminal's red.
- `/theme` keeps a theme until haest exits; haest never writes
  `config.toml`, so add the `theme = "..."` line it prints.
- `haest attach` has no `/theme`; the `theme` setting applies there, and
  to `haest ctl events` at a terminal.

Approval asks:

- An ask's text (its tool name, description and command) shows every
  control character and every whitespace character but a space and a
  newline, every format character (the bidi controls, the zero-width
  characters), every default-ignorable code point, every character that
  draws as blank cells, and the four marks a terminal draws in two
  columns that `unicode-width` measures in none (U+302E, U+302F,
  U+16FF0, U+16FF1) as its escape (`\u{202e}`, `\u{3164}`), a tab
  as `⟨tab⟩`, at the terminal, in haest-gui and in an editor's permission
  dialog alike, but its letters as they are, right-to-left ones
  included. A combining mark stays as it is too, up to 4 on one
  character (past that each shows as its escape, a run of them
  counted), and draws on the character before it, so one over a letter
  can make it read as another (`e` and U+0301 read as `é`). haest tells
  a mark by the width `unicode-width` gives it (none), so a mark it
  gives a column escapes that cap: U+2D7F, the Tifinagh consonant
  joiner, piles on one character as often as it is written. Telling it
  by its general category would need a table of its own, a dependency
  for one character. Where text is
  laid out by the bidi algorithm (haest-gui, an editor, a terminal that
  does it), the neutral characters between two right-to-left letters
  (`/`, `.`, a space) are drawn right to left with them: `rm ./א/../ב`
  shows as `rm ./ב/../א`. Digits there move with them too, a number
  keeping its own order: `rm ./א/12/ב` shows as `rm ./ב/12/א`. Every
  character is there and shows as itself, only in another order:
  read a command with right-to-left letters in it with that in mind.
  Escaping them would make every Hebrew or Arabic name unreadable.
- Where padding could push the rest of a command out of sight (haest-gui,
  an editor's dialog, the terminal's question), a long run of it shows
  counted: `⟨300 spaces⟩`, `⟨9 of \u{feff}, \u{200b}, …⟩`,
  `⟨5 lines of \u{3164}⟩`. Such a count, `⟨tab⟩` and an escape such as
  `\u{202e}` are plain characters, and a command can hold the same
  characters itself: `echo ⟨300 spaces⟩` shows as it is, and holds no
  space between `⟨300` and `spaces⟩`. haest leaves a literal `⟨`, `⟩` or
  backslash as it is, since escaping them would garble every command that
  uses them. A count never hides a word break or a line's end: it names
  each kind of whitespace it holds, and the whitespace or U+FEFF at
  either end of it shows apart from it. It does not say how many of each
  kind it holds, nor their order inside it, and a combining mark between
  two characters of padding is counted among them, named by its escape.
- At the terminal (the question, in line mode or the TUI's pane, and
  `haest attach`), an ask's tool name, description or command too long
  for the screen is drawn whole first, where the terminal's scrollback
  keeps it, under a heading of haest's own and in numbered rows haest
  wraps itself, then again with its start and its end, numbered the same
  way, how much is left out between them counted on a line of its own:
  `⟨412 more lines, 9120 characters, shown above⟩`. Drawn whole, an ask
  takes 500 rows at most, so a longer one is cut there too (`all but
  4503 shown above`), and its middle shows nowhere at the terminal: an
  ask that long is one to deny, or to read in an editor's permission
  dialog, which shows it whole. A terminal whose scrollback keeps fewer rows
  than were drawn above loses their start. The question takes its rows
  from the size of the terminal it is asked on, when it is asked. The
  lines that deny an ask, say it waits, show it to a watcher, or tell of
  a call an ALWAYS let through, its command under them, are laid out for
  the width of the terminal that draws them, 80 columns at most, in the
  rows 80 by 24 gives them, and what they leave out shows nowhere. A
  question a watcher draws (`haest ctl events`) is cut to the asking
  terminal's size, not the watcher's.
- At the terminal only haest's own words start a row of an ask, on a
  terminal as wide as the one it was laid out for, or wider. A
  command an ask holds (the model's) is drawn in numbered rows haest
  wraps itself wherever a line of it would wrap, in the question and
  under every line about the ask. A tool's name stays among haest's
  words (after `Allow `, in `Denied Bash: …`) only where it takes the
  one row it starts on, of one line, uncut, short of the row's last
  column where a character of haest's follows it (the TUI's pane would
  break before that character and take the name's last word with it);
  else it goes on lines of its own under a heading of haest's, in rows
  haest wraps after the indent, numbered when cut. A description takes
  the same rule in a line about the ask (`Denied Bash: tidy -- …`), and
  goes under a heading of its own there otherwise. The question keeps a
  description after `Allow <tool>? ` whenever it is uncut and no line of
  it wraps, however many lines it has, each line after its first
  indented under it; else the description goes on lines of its own
  under the row that asks, with no heading, in rows haest wraps after
  the indent, numbered when cut.
  Neither is haest's or a mod's alone: the tool's name of haest's ask to
  load a mod file is the file's path, which the model picks when it
  writes the file, and a Bash ask's description says why a host's
  `AutoJudge` asks (`BashVerdict::Ask`), which a judge that is itself a
  model can shape. What is left: any line of a description or a command
  that starts after the indent can read `  Allow Bash? …` or
  `  [y]es / [a]lways / [N]o:`, two columns in from where haest's own
  rows start. That is any row of a part on lines of its own, and, in the
  question, each line after the first of a description kept after
  `Allow <tool>? `, which stands right above the row that answers.
  `haest attach` asks an approval as one process does, so its question,
  and its line that says the ask waits there, are laid out as one
  process lays out its own, for the terminal attach draws on; it and
  `haest ctl events` lay out a watcher's line about an ask, and the line
  for a call an ALWAYS let through, from the ask's own frame, for their
  own terminal's width, 80 columns at most. The lines the asking process
  draws itself, the one that denies an ask, the one that says it waits
  for that terminal, and, where peers watch and may not answer (no
  `command` control socket or broker link that answers asks), the one
  for a call an ALWAYS let through, reach them as a notice, text laid
  out for the asking terminal: on a narrower terminal there it wraps,
  and text the ask holds can start a row. A notice holds its text alone,
  not the ask, so a peer cannot lay it out again. Line mode draws a
  notice as it came, the asking terminal's own too, so where haest's
  words in one are wider than the terminal they wrap where it wraps,
  inside a word (`--ap` / `provals=false`). The TUI's pane breaks them
  at a space, and so does line mode the question and the lines it lays
  out from an ask's frame.
  Where peers watch and may not answer, `haest ctl events` draws the
  terminal's question itself as the asking process laid it out, for the
  asking terminal's width. On a watcher's terminal narrower than that,
  a row of it wraps where the watcher's terminal wraps, and text the ask
  holds can then start a row that reads as the question's own
  `[y]es / [a]lways / [N]o:`. The watcher cannot answer that question,
  so such a row cannot steer an answer; it can mislead whoever reads the
  watch. The fix belongs where a renderer draws a question it does not
  answer (`render/held/question.rs`, `Renderer::ask`): every row of it
  after the indent, so nothing the ask holds starts one. Breaking its
  rows at spaces instead (as `kept_rows` does elsewhere) would make
  such a row likelier.
  haest-gui and an editor number a command, and haest-acp lays out its
  line for a call an ALWAYS let through, for 80 columns, the width of a
  line about an ask, not for their window's width. haest-gui's own lines
  about an ask draw its tool's name and description as written, in a
  window with no question to fake.
- In an editor's permission dialog, an edit's or a write's diff is the
  file's own text at the file's real path, as the editor needs them to
  show the change truly, and a file tool's call is located at that path
  so the editor can follow it: a bidi control or a character that draws
  as nothing in the text or the path reaches the editor as it is, and
  whether it shows is the editor's. The call's title (its path) and why
  haest asks are escaped.
- The title of a call that is neither a shell's nor an edit's (a read's
  path, a pattern, a URL, a tool's name) goes to the editor with a
  backslash before each character that starts Markdown (`\[`, `\_`,
  `` \` ``, `\<`, and `#`, `>`, `-` at a line's start) and each that
  smart punctuation would change (`\'`, `\"`, `\-\-`, `\.\.\.`), as Zed
  draws it as Markdown with smart punctuation. An editor that draws such
  a title as plain text shows those backslashes. A shell's title goes as
  it is, as Zed draws it as plain text, and so does an edit's or a
  write's, which Zed escapes itself.
- In an editor's permission dialog, why haest asks (an ask's
  description, which a mod writes) and an ask's command or file go as
  Markdown code blocks, so an HTML comment or a link reference
  definition in them shows as written. Only the plan an ExitPlanMode
  ask shows is Markdown, drawn as the editor draws the agent's text. A
  link reference definition (`[x]: https://...`) or an HTML comment in
  the plan draws as nothing there, but the model still reads it as part
  of the plan.
- A mod may rewrite a call's input before the gate asks on it (a hook's
  `updatedInput`). In an editor's permission dialog, an ask on a command
  then shows the command that runs below the call's title, which is the
  model's. An ask on an edit or a write shows the model's diff, as the
  editor was told it, not the rewrite.
- An ask to load a mod file is located at the file, so the editor can
  open it, unless the file's path holds a character `approval_text`
  escapes: a location is the real path, which the editor draws its own
  way, and this call has no diff that carries the path anyway. Then only
  the call's title, escaped, names the file. The ask to
  unload a mod file that was deleted is located nowhere: there is no file
  to open.
- A call made for an ask the editor was not told of (a mod file's load,
  a command of a subagent it is not shown) ends completed when the human
  allowed it, and failed when they denied it or haest gave the ask up.
  Completed says the human allowed it, not that what the ask held up then
  ran well.
- An ask names the subagent whose call it holds up, never the
  conversation's own agent, so haest cannot tell an ask of the main
  agent's from one a mod made without naming its subagent. When a
  subagent still holds a call of the same tool with the same id (a
  provider that numbers its calls per answer), the main agent's ask goes
  on a call made for it, titled with its command or its tool, its preview
  in the dialog: never on a call that could be the other agent's.
- haest-gui marks the card of the call an ask holds up by the ask's
  subagent and the call's id. An ask that names no subagent (one a mod
  made without naming it, or any ask of a haest of 0.11.1 or older)
  marks the main agent's call of that id, even when the call it holds up
  is a subagent's.

What the human typed and the stop gives back (Esc, Ctrl+C, `interrupt`),
and the places it does not reach:

- A line sent into a running turn (`haest attach`, haest-gui, an ACP
  client's prompt) enters the conversation at the next step's end that no
  stop cut. Once it is in history it is not given back, though the model
  may not have answered it yet: a stop that comes after that step's end
  leaves it there. A step the stop cut lands nothing; a supervisor's stop
  (`suspend`, a `close`) still lands it, so a durable turn's resume has it
  in its records.
- The same holds for a durable turn whose wait is not due yet: what the
  human typed enters history as the resume replays, before any model
  call. A stop that came before then gives it back; one after, not.
- With durable turns on, a resumed turn the human stopped gives back their
  line, and what the `max_agent_turns` gate held for it stays and runs
  next: it keeps haest's note that it was held until the human posted,
  though the human's line is gone.
- A line also comes back with no stop when a durable turn whose wait's
  end cannot be written to the session file (a full disk) leaves it
  unread twice: the second try ends before reading it too.
- Lines given back (`haest attach`, haest-gui, the conversation's own
  prompt) go in the order they were sent, however many replies bring them
  back, while what the human types now still starts with them as they
  were put there. Once the human sent or edited that part, the next one
  given back starts afresh, in front of it all.

Where what the human typed is still lost, or runs after their stop:

- `haest --bg "first prompt"`: that first prompt has nobody waiting on
  its turn (`daemon/host.rs`), so a stop before a turn reads it drops it.
- In one process, Ctrl+C is always the session's stop, but it is told,
  and a second one quits, only while a turn runs (the stream says so, or
  the agent's own turn does). In the instant between one of the session's
  turns and the next, the stop gives back what the human sent that waits,
  and a turn that is not the human's (an arrival's, another program's
  input) still runs.
- At the line prompt, what was typed while a slash command ran is kept at
  its Ctrl+C by the same watch that stops turns, while the command's own
  stop gives the prompt back: the prompt can take the terminal first, and
  then the terminal flushes that input with the signal, or the editor
  reads it as keys.
- At the line prompt, there is an instant as each read opens and closes
  where the prompt holds the terminal and rustyline has not put it in raw
  mode yet (or has put it back): a Ctrl+C typed then is a signal, and what
  was typed ahead of it may go either way, as above. A Ctrl+C in the
  instant after the read opened and before the editor went raw (in the
  TUI, before the pane heard of the read), or one whose signal reaches
  haest's watch only after the read opened, also sends back the next
  line typed, unsent.
- In the TUI with `wake_on_arrival`, a turn haest starts by itself is
  drawn a moment before the pane hears that its read was withdrawn
  (`tui.rs`, `read_until`). A Ctrl+C or Esc in that moment is the
  prompt's: Ctrl+C drops what the composer holds, and neither key stops
  the turn.
- An approval asked at the terminal drops what was typed ahead of it
  (`ask.rs`, `read_answer`): a key meant for the prompt must not answer
  the ask. Lines typed during a turn before an ask came are gone once it
  is asked.
- The line editor keeps the draft aside while Up shows older lines: when
  `haest attach` gets a line back while Up shows one, its read gives way
  and opens again on what Up showed, the line given back in front, and the
  draft the human was writing is lost. The TUI's composer keeps it.
- An ACP client's prompt that a cancel gives back unread is answered
  `cancelled` (haest-acp): ACP has no way to say "unread", and a client
  that takes `cancelled` as the end of that prompt does not put its text
  back where it was typed, so the human types it again.
- A session closed (not stopped) while a `prompt.submit` hook still has
  the human's line answers that turn's caller `closed`: a close is not the
  human's stop, so the line is not given back to be put where it was
  typed.

Elsewhere:

- A message sent while a turn runs (`queued_input = steer`) joins the turn
  at its next step, not at once: after the tool calls that run, or after
  an answer that would have ended the turn. A tool call that runs long (a
  five-minute command) or a long streaming answer is never cut short for
  it, so the message lands once that call ends. Until then it is queued,
  and Esc or Ctrl+C gives it back unsent.
- At the line prompt (`ui = line`) nothing is read while a turn runs: the
  line editor and the running turn would fight for the terminal (its raw
  mode, the turn's lines, an approval asked), so a line typed then is read
  once the turn ends, and runs as a turn of its own. The TUI's pane
  (`ui = tui`) sends it at once; so do `haest attach` and `haest ctl send`.
  A message another program sends during a turn is shown at the line
  prompt as one dim `queued: <text>` line when it arrives; at most the
  first few waiting texts ride the status frame (`Snapshot::waiting`),
  so a sixth waiting message is counted in `queued` but not listed.
- At the line prompt (`ui = line`), a turn haest did not start for you (a
  background subagent's or job's end, another program's message) starts by
  itself (`wake_on_arrival = auto`) only where the line editor can print
  above its prompt: stdin and stdout are terminals, and `TERM` is not
  `dumb`, `cons25` or `emacs` (the line editor's own list); `NO_COLOR`
  makes no difference. Elsewhere it waits for Enter, and so does an
  approval a background subagent asks meanwhile. Nothing is lost: it
  waits in the inbox. `haest attach` at such a terminal runs the turn
  anyway (the background session starts it), but an approval waits for
  Enter there too, and a second Ctrl+C at its question, which detaches,
  leaves only after one more read of the prompt: it waits for one Enter
  or Ctrl+D, another Ctrl+C does nothing, and a line typed there is
  dropped.
- The line editor (rustyline 19) has no call that ends a read, so haest
  ends one the way rustyline itself does on SIGINT, raised from inside
  the read (`prompt/line.rs`). While a history search (Ctrl+R) is open,
  rustyline reads keys alone and prints nothing above its prompt: a turn
  that starts by itself runs meanwhile, and shows where the prompt was
  once the search ends and the prompt gives way. An approval that finds
  the prompt in a search (it looks every half second) says it waits for
  Enter (shown once the search ends), and is asked once Enter ends the
  line. The same holds for rustyline's count prompt (Alt+digit). Where stderr does not take
  escapes, the row the prompt gave way on stays on the screen above the
  turn.
- Unix only (macOS, Linux).
- `ui = "tui"`: resizing the terminal redraws the pane at the bottom, but
  lines already written above it into the scrollback stay wrapped at the
  old width; a terminal that rewraps its own lines (most do) shows them
  as it chooses.
- `ui = "tui"` on a terminal other than haest's controlling one
  (`haest --ui tui > /dev/ttys005`, a harness that embeds haest): the
  pane is measured on the terminal it draws on, but a resize of that
  terminal sends haest no SIGWINCH (the kernel signals only the terminal's
  own foreground jobs), so the pane follows the new size at its next draw
  (the next key, or the status row's next tick during a turn), not at
  once.
- `haest attach`'s pane does not say `sandbox` on its first row, even
  when the session holds its edits until `/apply`: what a session tells a
  watcher when it attaches (its `hello`) carries no workspace mode.
- The `claude` profile reads part of Claude Code's setup, not all of it
  (see [The `claude` profile](../README.md#the-claude-profile)).
- On OpenRouter, a model's reasoning can arrive in one piece just before
  its answer instead of streaming, whenever haest sends OpenRouter's own web
  search tool (`openrouter:web_search`, sent for every engine
  [`web_search`](settings.md#web_search) names except `exa` with an Exa
  key; seen with `native`, which
  the `claude` profile sets). OpenRouter holds the reasoning back while that
  tool is in the request; with `web_search = "off"` the same model streams
  it (DeepSeek v4.1 flash, 2026-12-07: 1 piece with the tool, 58 without).
  To keep both search and streamed reasoning, set `web_search = "exa"` with
  an `EXA_API_KEY`: haest then runs the search itself as its WebSearch tool,
  through Exa on your key, and sends no server tool (see
  [`web_search`](settings.md#web_search)).
- A shell or HTTP hook in Claude Code's dialect runs Claude Code's hook
  scripts as they are, but haest's events take less than Claude Code's: an
  `ask` refuses the call, a prompt cannot be refused, `continue: false` is
  ignored, and matchers are haest's, not regular expressions. The list is in
  [haest-bridges' README](../crates/haest-bridges/README.md#dialects).
- `Read` takes Claude Code's `pages` parameter (a PDF page range) but
  cannot honor it: haest attaches a PDF whole and has no page-range
  reader. A well-formed range on a PDF is refused with a correction
  (read the whole PDF); on any other file it is an input error. The range
  syntax is validated either way.
- In an editor, a skill's or a mod's command whose name holds a
  character `approval_text` escapes is listed by its escape, which names
  no command: picking it runs nothing. Its description is escaped too.
- In an editor's list of saved sessions, each session's directory
  (`cwd`) is the real path a session file names, as the editor needs it
  to open the session there: a bidi control or a character that draws as
  nothing in it reaches the editor as it is, and whether it shows is the
  editor's. The session's title is escaped.
