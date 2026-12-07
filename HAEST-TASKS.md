# HAEST-TASKS

The shared task list, so work can be divided without two agents building the same thing.
Decisions live in `PLAN.md`; the rules in `CONTRIBUTING.md`. This file only says who does what.

## How to claim

1. Edit THIS file in the main checkout (`/Users/jonas/projects/haest/HAEST-TASKS.md`), never a
   worktree's copy: a claim in a worktree is invisible to everyone else until it merges.
2. Pick an `open` row. Set `Status` to `claimed`, put a fresh random token in `Owner`
   (`openssl rand -hex 3`), and name your branch or worktree.
3. Create `/Users/jonas/projects/haest/.claude/work/<token>.md` (absolute path in the main
   checkout, also from a worktree) and keep it current: what you are doing now, what is done,
   what is next, files you hold, what you are waiting on. Local to this machine, not tracked.
4. Commit the claim on its own (`tasks: claim T3`), so `main` shows it. Update the row when it
   changes: `claimed` -> `review` -> `done` (merged, with the commit), or back to `open` if you
   drop it. Drop it loudly: say why in `Notes`.
5. One token per agent, reused for every task it holds. A row with a token and no recent
   update in its work file is stale: ask the owner before taking it.

Status: `open`, `claimed`, `review`, `blocked` (needs Jonas or another task), `done`.

## Tasks

| ID | Task | Status | Owner | Branch / worktree | Notes |
| --- | --- | --- | --- | --- | --- |
| T1 | B2 remainder: a soft-cap wind-down ends as `EndTurn`, so a parent reads it as success. Add `error_kind` and `limit` to `TurnOutcome` and `LoopEvent::TurnEnd` (about 22 construction sites; session file and `--json` gain fields), carry the kind into the sub-agent marker, count a wind-down as stopped early. RED test first. | claimed | 62a1ba | `wt/b2-winddown` | follows B2 (`9a282f6a`) and F2 (`2da7b9c6`) |
| T2 | F2 remainder: opt-in clamp-and-retry for OpenRouter's "can only afford N" (N parsed from the message text only, floored, say it was clamped). Off by default (D22). | claimed | 62a1ba | `wt/or-clamp` | publish gates (semver-checks, public-api diff) before any release |
| T3 | F1: queued messages shown as queued, with their text (line mode, TUI, later fullscreen). Today `tui/status.rs` shows only "N waiting". Typed-ahead texts are in `App.typed` (`tui/app.rs`); messages already queued in the session arrive as a count, so `Handoff::Status` changes. Needs a screenshot beside a mockup and `impeccable` on the result. | claimed | 62a1ba | `wt/queued-msgs` |  |
| T4 | A real progress line for `/compact` in line mode and TUI (spinner or elapsed seconds). B3 only prints "Compacting the conversation..." first (`30ea2aff`). The wire `status` doc names "compacting" as a future state. | claimed | 62a1ba | `wt/compact-progress` |  |
| T5 | Fullscreen UI mode `ui = "fullscreen"` (D91, G15). Order: A1 retained transcript, A2 viewport, A3 alt-screen lifecycle, A4 dump on exit, A5 scrolling, A6 setting and docs, A7 gates and review. Then the sidebar (TASKS, AGENTS) and the question modal with tabs. About 1 day for the mode, +0.5 day sections, +1 day in-app selection, 3 to 4 hours docs and gates (±50%). | claimed | 62a1ba | `wt/fullscreen` | Jonas: "go", and Q1 (move inline into fullscreen, or add beside it; I recommend keeping both for a week) Jonas, 2026-12-06: "go for all tasks". Q1 taken as my recommendation: keep inline AND add fullscreen. 2026-12-07 (Jonas picked U4, from mochi.nvim's design guide): design rules for the sidebar and the modal added to `.claude/temp/briefs/t5.md` (selection stripe + `▎`, one accent, a symbol per state, keys where they act, the selectable list as ONE module outside `fullscreen/` that T13 reuses). |
| T6 | `/disable-tool <name>` and `/enable-tool` (D92, G16). Refuse (default; tool stays listed, cache kept) or hide (one cache miss). Builds on `Mods::disabled_tools` in `haest-runtime/src/tools.rs`. | claimed | 62a1ba | `wt/disable-tool` | Jonas: refuse or hide. P1: haest has no ask tool (asking is ANVIL), so `/disable-tool ask` has nothing to disable; `/anvil off` does that Jonas, 2026-12-06: "go for all tasks". Taken as refuse (the row's default); hide stays a later switch. |
| T7 | Paste follow-ups (B1 limits): the first turn started from a command-line argument is not covered by `KeptPastes`; Ctrl+Z during a turn leaves the mode on in dash and bash 3.2; `--ui tui` has no pty paste test; `tests/paste.rs` had no independent review. | claimed | 62a1ba | `wt/paste-followups` | O1 (typing-speed heuristic for terminals with no brackets) was judged not worth it |
| T8 | Built-in `freehand` profile (Freehand, arXiv 2612.02442): bash only, no Code/agents/web search/MCP/skills/instruction files/ANVIL, a short identity with no workflow. Tests: the profile's settings, and its system prompt stays under 250 words. | done | c7e4f1 | `e183e722`, `1c29322d` | Not built: the model-editable history and the token/cost/time meter from the paper |
| T10 | Freehand's editable history and meter (microsoft/FreeHand `agent.py`): settings `history_file` and `meter`, on in the `freehand` profile. Before every main model call: adopt an edited history file (edited messages + this turn's tail), add a `[haest]` note/meter user message after tool results, rewrite the file. A new session record keeps an edit across resume. | done | c7e4f1 | `2c8b83a1`..`04f8710e` | Jonas, 2026-12-06: "Build the Freehand paper's model-editable history and token/cost/time meter for the freehand profile." Two review rounds, then clean. Optional nits left: live and replay pick different media after a crafted FNV-1a collision of the model's own images (resolve newest-first on both sides); replay drops a host-written History record holding raw media as corrupt; a 400 from something else undoes a pending edit (as FreeHand does). Publish gates (semver-checks, public-api diff) not run: new `Fs::read_plain`, `Agent::push_message`, `SessionRecord::History`, `ReplayedSession` now non_exhaustive. |
| T9 | Freehand eval: `evals/code` runs a `freehand` arm against haest's default, on Haiku first (Jonas, 2026-12-06: "use simple models we know of, haiku for example"). | done | c7e4f1 | `f4ca6a2b` | P1: the paper says freehand wins on frontier models and loses on lower tiers, so a Haiku-only run tests the losing side; the model is a flag. Result: all arms 12/12, freehand ~23% cheaper; the tasks saturate (evals/code/RESULTS.md) |
| T12 | BUG: the TUI composer edits by `char`, not by grapheme cluster (`tui/composer.rs` `before`/`after`, `up`/`down` columns). Backspace after 🇸🇪 leaves a lone 🇸, after 👍🏽 leaves 👍; Left/Right/Delete stop inside a cluster, so in an NFD path pasted from Finder the caret lands between `e` and its accent and typing there corrupts the text. Up/Down keep the column in chars, not display width. RED test first. | done | e85e68 | `fceb66d2`, `b8caf760` | Found while comparing with mochi.nvim (2026-12-07). Also fixed: Ctrl+W or Alt+B after a non-breaking space (Option+Space) or U+3000 panicked; a tab was drawn as nothing; Ctrl+E stopped inside CR LF. `tui/composer.rs` is 310 lines, just over the ~300 guide: moving its free text-position functions out takes it to about 265 |
| T16 | BUG: saving the prompt's history changes the umask of the whole process. rustyline 19's `FileHistory::save` (`history.rs:725-727`) sets it to `0o177` around `File::create`, so a directory another thread creates meanwhile gets mode `0o600` and nothing can go into it ("Permission denied"). haest saves through it at the REPL's end (`prompt.rs` `save`, `tui/composer.rs` `save`), while background work may still create directories; in tests, `the_history_file_is_the_line_prompts` breaks parallel status-row tests (3 of 3 runs). Fix: write the history file ourselves in rustyline's `#V2` format with `OpenOptions::mode(0o600)`, which touches no process-wide state. | done | e85e68 | `dba81c1f`, `89bd7351` | Review found the first fix rewrote the ONE shared history file (`data_dir/history`) from memory, so a haest that quit idle wiped lines another had saved; now each haest merges its own new lines under the lock. Found by T12's worker (2026-12-07), verified in rustyline 19.0.0's source. Worth reporting upstream (needs Jonas's yes to post) |
| T17 | The composer shows a ZWJ emoji (`👨‍👩‍👧`) as `👨\u{200d}👩\u{200d}👧`: `inert` (haest-mods `text::hides`) escapes the zero-width joiner, and the shown escape is 22 columns, so it can overflow a narrow pane. The escaping is a security rule (nothing hidden reaches the terminal), so the fix needs a ruling: let a ZWJ through only between two emoji (Extended_Pictographic), or keep escaping it. | open |  |  | Found by T12's worker (2026-12-07) |
| T13 | Fuzzy picker in the pane (from mochi.nvim, U1). A list grows up from the composer and filters as you type (`nucleo-matcher`, the matcher Helix and mochi use); the selected row is a tinted stripe with `▎` in the accent; Enter picks, Esc closes. For `/` commands (today a dim row of names and Tab to the shared start, `tui/composer.rs` `complete`), `/model` (the catalog), `/theme` (today a numbered line prompt, `repl/theme.rs`; preview the theme while a row is selected), later `@file`. | open |  |  | Reuses T5's selectable list module (T5 brief) rather than a second one; start after T5's list lands or build that module first and let T5 take it. New dependency: `nucleo-matcher`. Screenshot beside a mockup and `impeccable` on the result |
| T14 | Shades and meters in the palette (from mochi.nvim, U3). Ask the terminal for its foreground (OSC 10) in the same round trip as the background (OSC 11, D88) and derive border, faint and muted by mixing background toward text (mochi: 22%, 35%, 60%); keep `DIM` where either is unknown. Use them for the rules, the footer and hints, so secondary text has levels instead of one `DIM` (8 sites). The context readout becomes a short bar (`▰▰▱▱▱▱ 34%`) that turns warning, then error, past set levels. | open |  |  | Calinator (2026-12-07) tests every theme for WCAG contrast (4.5:1 text, 3:1 symbols); the derived shades should pass the same floor |
| T15 | Review the sandbox's diff before `/apply` (from mochi.nvim's agent diff review, U2). Today `/changes` prints the diff and `/apply` writes all of it (`haest-runtime/src/slash.rs`). A screen per file and hunk: accept (y) or reject (n), a comment (c) on a range of lines that goes to the model as the next turn, then apply only what was accepted. | open |  |  | Needs T5 (a fullscreen viewport). Needs a PLAN row first: how a partial apply and the comments reach the runtime |
| T11 | Background arrivals wake an idle conversation. Today a finished background agent or job, or a peer's message, that arrives while the prompt is open only prints `haest takes it when you press Enter.`: the REPL holds the session while the prompt waits (`repl.rs`, `driver.rs` `holds`, `inbox.rs` doc). Jonas, 2026-12-06: "I want signals to bubble". The arrival should start its turn by itself, in the TUI first (the pane keeps what the human typed), line mode if the terminal allows it, else a documented limitation (D24). | claimed | 62a1ba | `wt/wake-on-arrival` | D22: a setting `wake_on_arrival`, default on at a terminal by Jonas's ruling (as D77/D78), so a host and `--stdio` keep what they do |

## In flight, not mine

| Worktree | Branch | Last commit |
| --- | --- | --- |
| `.claude/worktrees/ask-agent` | `wt/ask-agent` | `6c7f5fbe` refactor(gui)!: `holds` takes one typed `CallKey` |
| `.claude/worktrees/pty-flaky` | `wt/pty-flaky` | `05968292` test(cli): the MCP ending tests stop asking a server that could not run |
| `.claude/worktrees/review-ask2` | detached `6c7f5fbe` | a review checkout of `ask-agent` |

## Done

| ID | Task | Merged |
| --- | --- | --- |
| B1 | Pasting several lines while a turn runs submitted each line as its own turn (bracketed paste was off between prompts) | `b8c41db4` |
| F2 | OpenRouter and provider errors typed (`ErrorKind`), a remedy line, 402 with `Retry-After` retried | `2da7b9c6` |
| B2 | A sub-agent that was capped, failed or crashed is an error result to its parent | `9a282f6a` |
| B3 | `/compact` said nothing while the summary was written | `30ea2aff` |

## Jonas's side

- Raise the OpenRouter key's weekly limit (its key page), or keep `anthropic:` models for sub-agents.
