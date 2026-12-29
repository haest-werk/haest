# Working on haest

- **Keep the behaviour, don't reinvent it.** What haest does is defined by
  its tests and doc comments: read the code's tests and docs first, and keep
  their intent.
- **Use the extension points and paradigms haest already has; never invent a
  new one where one fits** (Jonas, 2026-12-07, a standing rule). Before a
  design adds a hook, a setting shape, a config table, an alias mechanism, a
  verdict type or a wire field, find what does that job today (a mod's
  `tool.before`/`tool.after`, `[[hooks.<event>]]`, a registry key and its
  generated flag, a mod command, a `Snapshot` field) and extend it. Name
  in the design what it reuses; a new mechanism needs a written reason why
  nothing that exists fits.
- **A tool or loop protocol with a Claude Code counterpart takes Claude
  Code's shape** (Jonas, 2026-12-10, a standing rule). That means the same tool name,
  the same base parameters (names, types, required set, enum values), and
  the same behavior, including how a turn or a subagent ends and what the
  loop sends back. haest may add an optional parameter or widen an
  enum. It never renames, retypes or drops a base parameter, and never
  invents a tool where Claude Code has one. The reason: haest runs the
  labs' paid models (Anthropic direct, OpenRouter), and they are trained on
  their lab's own harness. A familiar shape gets called right by habit and
  an unfamiliar one gets called wrong: T78's invented `EndTurn` is what
  Claude 5 models misused (T92). Before a design adds or changes a tool,
  read the counterpart's schema in a live Claude Code session and name it
  in the design. Record every deviation and its reason in the commit
  message. Other labs' models probably carry the same habit for their own
  harness (Codex for OpenAI). A per-family shape needs a measurement
  first.
- **The contract is in `haest-core`** (`messages`, `provider`, `tool`, `fs`,
  `workspace`, `events`, `deps`, `agent`). Change it only when a change truly
  needs it, and say so in the commit message.
- **The wire is the line between a front end and the conversation** (PLAN
  D94). A front end (the line mode, the TUI, `attach`, haest-gui) or an
  adapter (`-p`, `--json`, `--stdio`, ACP, the broker link) reads haest-wire
  frames and sends haest-wire requests, nothing else: no `Runtime` and no
  `SessionHandle::with` in a front end, no terminal in a session's `Ui`. A
  feature a front end needs that the wire lacks goes onto the wire first,
  then into the front end. The gaps still open are PLAN G17.
- **Agnostic.** haest ships to anyone: no person's name, no host-specific path or
  product name in code, prompts, defaults or fixtures. A host injects what it needs.
- **One name per concept**, across every crate. "Host" means only the app that
  embeds haest (a CLI, a web app, a test). What a host implements is named for
  what it is, never "host": `AgentHooks` is its say in the loop,
  `ToolServices` what it offers every tool (publish, inner calls, debug lines),
  `SubagentParent` what the subagent hub builds a subagent from, `ModUi` how
  mods reach the human, and haest-runtime's `Ui` how the runtime does.
  `RuntimeHooks` is haest-runtime's own implementation of the loop's hooks.
  The words haest settled on:
  - **cap**: a maximum that stops something (`TurnCaps`, `ConversationCaps`,
    `VmCaps`, the settings' `CapSettings`). "Limit" is only
    `remedy::Limit`, which also covers `SandboxEdits`, no cap.
  - **`model_spec`**: the `provider:model` string, in every field, parameter
    and setter; `model` is the provider's own id (`ResolvedModel::model`).
  - **`*Options`** is what a host hands a constructor in Rust
    (`GenerateImageOptions`, `ModOptions`); **`*Config`** names only an entry
    read from a file (`McpServerConfig`, `CustomProviderConfig`).
  - A tool struct is the name the model calls plus `Tool`
    (`GenerateImageTool`).
  - **`with_*`** is a consuming setter that cannot fail (`self -> Self`,
    `#[must_use]`), and nothing else: a constructor is `new`, `from_*` or
    `new_with_*`, a fallible add `try_*`, a merge is named for what it
    makes (`overlaid`), and what changes every clone of a shared service
    takes `&self` as `set_*` (`Ledger::set_remedies`).
  - A setter for an optional field takes the value (`with_name(impl
    Into<String>)` sets it), never `impl Into<Option<_>>` or `Option<&str>`:
    a caller holding an `Option` calls it only for `Some`. Where a caller
    really needs to clear a field that has a default, that is a setter of
    its own, named for it (`without_app_title`). A flag's setter takes the
    bool (`with_background(bool)`), never a no-argument `in_background()`.
  - A line to the human is **info / warn / error / debug**, on `Ui`, `ModUi`
    and `ModEnv` alike. A tool tells the human what it did in its result;
    the one line `ToolServices` takes is `debug`, for the diagnostic log.
  - **subagent**, one word. `AgentDeps` is one agent's own parts (tools,
    system prompt); `SharedDeps` what every agent of a conversation shares.
- **Errors are types.** No `Result<_, String>` and no `anyhow` in a library's
  public signatures: a `thiserror` enum with one variant per case a caller can
  act on, each carrying the values it names (`TaskError::UnknownId { id,
  existing }`), and the source error when there is one, as its source
  (`#[source]`, `#[from]` or a field named `source`). Its `Display` is its
  own words, never its source's: a variant with a source does not print it,
  or the chain says that cause twice (`ConfigError::Read` is `"cannot read
  {path}"`, not `"cannot read {path}: {source}"`). Show any error to the
  human or the model with `haest_core::error::report`, which walks the
  chain; `{e}` alone
  drops the cause. A trait a host implements may return
  `haest_core::error::BoxError` (`Box<dyn Error + Send + Sync>`) when haest
  only shows the error (`Mod`'s events, `AgentHooks::before_model_call`).
  A private parser may keep `String`.
  Binaries (haest-cli) use `anyhow`.
- **No `Arc`, `Box` or `dyn` in a signature.** A plug point is held in its
  `<Trait>Ref` handle (`plug_ref!`), and a constructor or setter takes
  `impl Into<XRef>`, so a host hands in the value itself. A service a host
  shares is a cheap `Clone` whose clones are the one service, never an
  `Arc` the host wraps. One exception: a function that only borrows a file
  system for the call takes `&dyn Fs` (the net guard `&dyn Resolve`), since
  that borrow takes the value (`&MemFs`) and its handle (`&FsRef`) alike, and
  `&impl Fs` would refuse the handle: a handle never implements its own trait.
  A trait with a blanket impl (`KeySource` and `ModelResolver` for
  closures) is the exception: the compiler tries that impl on the handle
  and refuses it, so `&dyn KeySource` takes a handle as `keys.as_ref()`.
- **One path per item.** A library's modules are private and everything a host
  uses is re-exported at its root, once (haest-core, whose modules are the
  contract, is the exception). `pub` only for what a host or a plug-in author
  uses; what only the haest crates share goes in a `__private` module
  (haest-core's; haest-http's for what the crates that send share;
  haest-code's for the JavaScript engine haest-bridges' mod files run on;
  haest-mods' for how a mod file's handlers are asked and folded, how a
  host reads back AnvilMod's frame, the part of `approval_text`'s escape
  haest-cli draws every text through, `allowed_always`, the line
  haest-acp tells for a call an earlier ALWAYS let through, with the
  command beside an ask and under such a line, and `shown`, an ask's text
  in a screen's rows: cut and counted, numbered or indented where it
  would wrap, and the words of a line about an ask, so the hosts draw it
  alike, and `fenced`, the fence untrusted text goes in for the model). Only
  a crate released in step with the one it reaches into may use its
  `__private`: haest-issues, versioned on its own, uses public items only
  (no `__private` path and no `#[doc(hidden)]` macro such as `plug_ref!`;
  its `TrackerRef` is written out by hand). A
  re-exported crate (`reqwest` in haest-http, `rmcp` in haest-mcp) is part of
  the API: its breaking release is a breaking release of haest.
- **Wire-compatible serde.** Anything that lands in a session file or an NDJSON
  event keeps its JSON shape (camelCase keys, same tags): a session written by
  an older haest resumes in a newer one. A change to it is a breaking change,
  named in the CHANGELOG.
- **The CHANGELOG moves with the code.** A commit that changes what a host,
  a user or a mod author sees adds its entry under `## Unreleased` in the
  same commit (Added, Breaking changes, Fixes), naming the crate and the
  item. A release renames that heading to the version and date. Test-only
  and internal changes need none.
- **Breaking changes are allowed** when they make the API better, provided
  each one has an entry under "Breaking changes" naming the crate and the item.
  Never keep a worse public shape only to avoid a break. The release bump has
  to fit (a minor bump before 1.0), and `cargo semver-checks` has to agree.
- **Tests defend behaviour.** A test fails only when behaviour changed: never
  assert wording, formatting or source text.
- **Files stay small.** About 300 lines per `.rs` file, tests included in a
  `#[cfg(test)] mod tests` or a sibling `tests.rs`. Over that, split by concern.
- **Dependencies** a single crate uses go in THAT crate's `Cargo.toml`, not the
  workspace table (parallel work never collides there).
- **Gates before every commit:** `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo test --workspace` all clean (the doctests are in it), and the docs
  build the way docs.rs builds them, without a warning:
  `RUSTDOCFLAGS="-D warnings --cfg docsrs" cargo +nightly doc --workspace --all-features --no-deps`.
  That run alone catches a public doc linking to a private item
  (`rustdoc::private_intra_doc_links` fires only when private items are not
  documented). Neither run builds a crate without its features, and
  haest-session's docs name its `approvals`-only items, so they also get a
  no-feature run:
  `RUSTDOCFLAGS="-D warnings" cargo +nightly doc -p haest-session --no-deps`.
  The private items' docs get a run of their own, with the same
  flags and `--document-private-items`; docs.rs never builds them, so only
  this run checks their links.
  Neither run documents the CLI: its binary is `doc = false`, since it shares the
  name `haest` with the library. The CLI's docs get a run of their own, with
  the same flags:
  `RUSTDOCFLAGS="-D warnings --cfg docsrs" cargo +nightly rustdoc -p haest-cli --bin haest --all-features -- --document-private-items`.
  It writes the CLI's pages over the library's in `target/doc/haest`,
  and a later `cargo doc --workspace` counts as fresh and leaves them;
  `cargo clean --doc` brings the library's pages back.
  `cargo doc --workspace` builds every crate with the features the whole
  workspace turns on, so a link to an item only a feature brings in always
  resolves there. A host's own `cargo doc` builds a crate with its default
  features, or with fewer: each library crate with features builds its own
  docs both ways (a link to such an item takes a docs.rs fallback, as in
  `crates/haest/src/lib.rs`):
  ```sh
  for c in $(cargo metadata --no-deps --format-version 1 | jq -r '.packages[]
      | select(.features != {}) | select(any(.targets[]; .kind | index("lib")))
      | .name'); do
    RUSTDOCFLAGS="-D warnings" cargo +nightly doc -p "$c" --no-deps &&
      RUSTDOCFLAGS="-D warnings" cargo +nightly doc -p "$c" --no-deps --no-default-features ||
      { echo "docs of $c"; break; }
  done
  ```
  `.cargo/config.toml` turns on workspace feature unification (nightly
  cargo, T151), so a `-p` run builds a crate with every feature a sibling
  turns on: `-p haest-http --no-default-features` would quietly build
  `http` too. Every per-crate feature run here and in the docs loop above
  sets `CARGO_RESOLVER_FEATURE_UNIFICATION=selected` (cargo's old default)
  in front of it, so it tests the crate's own features.
  Code behind a feature no workspace crate turns on runs only when asked:
  `cargo clippy --workspace --all-targets --no-default-features -- -D warnings`,
  `cargo test -p haest-http --features http`, `cargo test -p haest-http --no-default-features`,
  and `cargo clippy -p haest-runtime --all-targets --features prompt -- -D warnings`
  with `cargo test -p haest-runtime --features prompt`. The CLI turns on
  haest-runtime's `durable`, so the workspace run covers it; alone, it is
  `cargo test -p haest-runtime --features durable`.
- **Before a release**, beyond those gates, every one of these passes. A
  mistake in the public API ships for good, so it is caught here. Run
  `cargo semver-checks`, `cargo hack` and `cargo publish --dry-run` with
  `CARGO_RESOLVER_FEATURE_UNIFICATION=selected` exported (they start
  cargos of their own), so each crate is checked with its own features,
  not the workspace's unified set:
  - `cargo semver-checks --workspace --baseline-rev <last release tag>`:
    the version bump fits what changed. It catches removed items, a new
    `#[non_exhaustive]`, a newly sealed trait and a lost auto trait (`Send`,
    `Sync`, `UnwindSafe`) on a public type.
  - `cargo public-api -p <crate> --all-features -s diff <last published version>`
    for every library crate that changed, read line by line: each added,
    changed or removed item is meant, documented and follows these rules.
    No tool sees whether the future of a public `async fn` or an
    `impl Trait` return is still `Send`: a compile-only test pins it.
  - `cargo hack check --workspace --each-feature --no-dev-deps`: every
    feature builds on its own. `--no-dev-deps` deletes the dev-dependencies
    from every `Cargo.toml` while it runs and puts them back at the end, so
    run it in a checkout of its own (`git worktree add --detach`) and never
    commit there meanwhile. Every pair of features
    (`--feature-powerset --depth 2`) takes over an hour: an occasional audit.
  - `cargo +<rust-version> check --workspace --all-targets`, with the
    `rust-version` from the root `Cargo.toml`, and the same in
    `crates/haest-gui` with its own: each version really builds. There,
    too, `RUSTDOCFLAGS="-D warnings" cargo +<its rust-version> doc --no-deps`,
    the same with `--document-private-items`, and its binary's own:
    `RUSTDOCFLAGS="-D warnings" cargo +<its rust-version> rustdoc --bin haest-gui -- --document-private-items`.
    haest-gui is outside the workspace, so the docs gates above never
    build its docs, and `cargo doc` leaves out a binary named as its
    library is. That last run writes the binary's pages over the
    library's, and cargo warns of the collision.
  - A review of the release diff by someone who did not write it, with
    every finding fixed or written down as a follow-up.
  - `dist plan --tag=vX.Y.Z` lists the four archives, the shell installer
    and `haest.rb` (a tag that is not haest-cli's version fails here), and
    `dist generate --check` passes.
  - `dist plan --tag=vX.Y.Z --output-format=json | jq -c . | wc -c` is
    under 120000 (0.11.0's: 104346). The Homebrew job gets that plan as one environment
    variable, Linux caps one at 128 KB (`Argument list too long`), and the
    plan holds the release's CHANGELOG section twice: a long section is
    what makes it grow.
  - `cargo publish --workspace --dry-run --locked` packages every crate
    and builds each one against the others' packages. Run it with a
    `CARGO_TARGET_DIR` of its own under `.claude/temp/`, removed after,
    and delete the `~/.cargo/registry/src/-*` dir it unpacked them to:
    cargo takes a registry crate as immutable, so a second run at the same
    version builds against the first run's copy of each crate, and fails
    on code that changed in between (2026-12-05: a function moved into
    haest-mods "was not there").
- **Releasing** is pushing `main` and its `vX.Y.Z` tag together. The tag
  runs `.github/workflows/release.yml`: it builds the binaries, makes the
  GitHub release, then pushes `Formula/haest.rb` to `haest-werk/homebrew-tap`.
  The workflow is generated: change `dist-workspace.toml`, run
  `dist generate`, commit both. Only a tag on a commit that has the workflow
  releases, so a version tagged before it never gets binaries.
  - The formula step needs, before the tag: the tap repo with at least one
    commit and a default branch the token may push to, and the Actions
    secret `HOMEBREW_TAP_TOKEN` in `haest-werk/haest`. That token is a
    fine-grained one owned by the `haest-werk` org, limited to the tap,
    with Contents: read and write (a classic token needs `repo`). Without
    either, the release exists and the formula step fails.
- **Lints live in one place:** the root `Cargo.toml`'s `[workspace.lints]`,
  which every crate takes with `[lints] workspace = true` (a new crate too),
  and clippy's settings in `clippy.toml`. No crate sets a lint of its own.
  The table keeps clippy's default groups and adds picks from restriction
  and pedantic, each group under a line that says why. When a lint is wrong
  for one item, put `#[expect(lint, reason = "...")]` on that item, the
  narrowest one that holds it; never a bare `#[allow]` (an `expect` warns
  once it is no longer needed). The one exception is a test-support module
  every test binary includes: each uses a different part, so it takes an
  inner `#![allow(dead_code, reason = "...")]`. Unsafe code is denied: a
  site that needs it claims it with an `#[expect(unsafe_code, reason = "...")]`.
- **A wrapper names every method.** A type that implements a trait over an
  inner value of the same trait (`ModTools` over a `ToolSource`, a subagent's
  hooks over the conversation's) puts `#[warn(clippy::missing_trait_methods)]`
  on that impl. Each method then forwards, or says why it does not: a method
  the trait gains later fails the gates there instead of quietly running the
  default in place of the inner value's. A tool over a tool implements
  `ToolWrapper` instead and names only what it changes: its blanket `Tool`
  impl is the one that takes the lint.
- **Docs are part of the API.** The lint table warns on a public item without
  docs: it gets a doc that says what it is for in plain words, and the types
  a host constructs or implements get a runnable example. Links between items
  are intra-doc links (`[`Agent`]`); a link to a file in the repo is an absolute
  `https://github.com/haest-werk/haest/blob/main/...` URL, because crates.io and
  docs.rs resolve a relative one against the wrong folder.
- **Worktrees** for parallel work live in `.claude/worktrees/<slug>` on a branch
  `wt/<slug>`; integrate with `git rebase main` then a fast-forward merge on `main`.
- **Commits:** `git commit -F - <<'EOF'` (quoted heredoc, never `-m "..."`), a
  conventional subject (`feat(core): ...`), no `Co-Authored-By` or other trailers.
