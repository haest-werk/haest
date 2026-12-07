//! The matrix's members, one way of ending each: what the subagent's model
//! does (a script, or a real provider over a fake HTTP), its tools and caps,
//! and what main does once it has started it.

use std::time::Duration;

use async_trait::async_trait;
use haest_core::{
    AssistantPart, SharedDeps, ToolRef, Tools,
    caps::SubagentCaps,
    provider::ProviderRef,
    threshold::Thresholds,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput},
    wind_down::WindDown,
    workspace::WorkspaceMode,
};
use haest_mods::{
    ApprovalAnswer, ApprovalGate, ApprovalMod, ApprovalRequest, ModEnv, ModTools, Mods, Prompter,
};
use haest_providers::{
    CompatOptions, CompatProvider,
    testing::{FakeEnd, FakeHttp, FakeReply},
};
use serde_json::{Value, json};

use super::super::{
    caps,
    fake::Host,
    support::{CALL_USD, Script, call, now, say},
};

/// The member's address: every case names it so.
pub(super) const NAME: &str = "member";

/// What main does once its Agent call is answered.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Main {
    /// It answers "ok": its turn ends.
    Says,
    /// Its next model call waits until it is cancelled: its turn runs on.
    Waits,
    /// It starts a background sibling first, which stops the member a minute
    /// in (StopAgent from someone other than its parent).
    WithStopper,
}

/// One way of ending, as a conversation to run.
pub(super) struct Member {
    pub script: Script,
    pub caps: SubagentCaps,
    pub host: Host,
    /// The conversation's deps, changed (thresholds); the clock is set apart.
    pub adjust: fn(SharedDeps) -> SharedDeps,
    pub main: Main,
}

impl Member {
    fn new(script: Script) -> Self {
        Self {
            script,
            caps: caps(),
            host: Host::default(),
            adjust: |d| d,
            main: Main::Says,
        }
    }

    fn capped(mut self, caps: SubagentCaps) -> Self {
        self.caps = caps;
        self
    }

    fn timed(self, secs: u64) -> Self {
        let time = Duration::from_secs(secs);
        self.capped(SubagentCaps { time, ..caps() })
    }

    fn tools(mut self, tools: Tools) -> Self {
        self.host.sub_tools = Some(tools);
        self
    }

    fn on(mut self, model: CompatProvider) -> Self {
        self.host.sub_model = Some(ProviderRef::new(model));
        self
    }
}

/// `first` on its first model call, then "done".
fn then_done(first: AssistantPart) -> Script {
    now(move |_, n| match n {
        0 => vec![first.clone()],
        _ => say("done"),
    })
}

/// A Glob call for model call `n`, with a pattern of its own.
fn glob(n: usize) -> Vec<AssistantPart> {
    vec![call(
        &format!("g{n}"),
        "Glob",
        json!({"pattern": format!("*.{n}")}),
    )]
}

/// A model that never answers: it waits to be cancelled.
fn hangs() -> Script {
    Box::new(|_, _| Box::pin(std::future::pending()))
}

/// A model that answers `parts` after `secs`.
fn after(secs: u64, parts: fn(usize) -> Vec<AssistantPart>) -> Script {
    Box::new(move |_, n| {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            parts(n)
        })
    })
}

/// A real provider over a fake HTTP that answers `reply`, once.
fn served(reply: FakeReply) -> CompatProvider {
    CompatProvider::new(CompatOptions::new("local", "k"), FakeHttp::new([reply]))
}

/// A stream that says "hi", then nothing, never ending.
fn goes_silent() -> FakeReply {
    let hi = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n";
    FakeReply::sse(hi).then(FakeEnd::Hang)
}

pub(super) fn answers() -> Member {
    Member::new(now(|_, _| say("done")))
}

pub(super) fn model_error() -> Member {
    let refused = FakeReply::status(402, r#"{"error":{"message":"no credit"}}"#);
    Member::new(hangs()).on(served(refused))
}

pub(super) fn capped_usd() -> Member {
    let usd = CALL_USD * 2.5;
    Member::new(now(|_, n| glob(n))).capped(SubagentCaps { usd, ..caps() })
}

pub(super) fn capped_steps() -> Member {
    Member::new(now(|_, n| glob(n))).capped(SubagentCaps { steps: 3, ..caps() })
}

/// Each model call takes 100 s: the third runs across the 250 s cap.
pub(super) fn capped_time() -> Member {
    Member::new(after(100, glob)).timed(250)
}

/// Its first call takes it past 40% of its own USD cap (main has none), so
/// the boundary tells it to wind down; then it concludes.
pub(super) fn wound_down() -> Member {
    let glob = call("g", "Glob", json!({"pattern": "*"}));
    let mut m = Member::new(now(move |_, n| match n {
        0 => vec![glob.clone()],
        _ => say("what I have"),
    }))
    .capped(SubagentCaps {
        usd: CALL_USD * 2.2,
        ..caps()
    });
    m.adjust = |d| d.with_thresholds(Thresholds::default().wind_down(WindDown::at(0.4).unwrap()));
    m
}

pub(super) fn panicking_tool() -> Member {
    let tool = call("p", "Panics", json!({}));
    Member::new(then_done(tool)).tools(odd("Panics", Does::Panic))
}

/// The host's own `on_subagent` panics on its loop events: its loop crashed.
pub(super) fn crashed() -> Member {
    let mut m = answers();
    m.host.panic_on_loop = true;
    m
}

pub(super) fn ends_thinking_only() -> Member {
    let thought = AssistantPart::Thinking {
        thinking: "nothing to say".into(),
        signature: None,
        redacted: None,
    };
    Member::new(now(move |_, _| vec![thought.clone()]))
}

pub(super) fn stopped() -> Member {
    Member::new(hangs())
}

pub(super) fn stopped_by_a_sibling() -> Member {
    let script: Script = Box::new(|req, _| {
        Box::pin(async move {
            if !req.system.contains("agent \"stopper\"") {
                return std::future::pending().await;
            }
            if req
                .messages
                .iter()
                .any(|m| matches!(m, haest_core::Message::Tool(_)))
            {
                return say("stopped it");
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
            vec![call("s", "StopAgent", json!({"name": NAME}))]
        })
    });
    let mut m = Member::new(script);
    m.main = Main::WithStopper;
    m
}

/// Its answer takes two minutes; main's turn waits on its own model meanwhile.
pub(super) fn caller_cancelled() -> Member {
    let mut m = Member::new(after(120, |_| say("done")));
    m.main = Main::Waits;
    m
}

/// The provider's own stall timeout (its default, `STALL_TIMEOUT`).
pub(super) fn stall_timeout() -> Member {
    Member::new(hangs()).on(served(goes_silent()))
}

/// No stall timeout: the time cap alone ends it.
pub(super) fn silent_stream() -> Member {
    let no_stall = served(goes_silent()).with_stall_timeout(None);
    Member::new(hangs()).on(no_stall).timed(300)
}

pub(super) fn tool_never_returns() -> Member {
    let tool = call("w", "NeverReturns", json!({}));
    Member::new(then_done(tool))
        .tools(odd("NeverReturns", Does::Hang))
        .timed(300)
}

/// A command the approval mod asks about; nobody answers, so its ask times
/// out (ten minutes) and is a Deny.
pub(super) fn ask_unanswered() -> Member {
    let shell = call("r", "Shell", json!({"command": "rm -rf build"}));
    Member::new(then_done(shell)).tools(gated_shell())
}

/// The same, under a cap shorter than the ask's timeout.
pub(super) fn ask_past_the_cap() -> Member {
    ask_unanswered().timed(300)
}

/// What a test tool does.
#[derive(Clone, Copy)]
enum Does {
    Panic,
    /// Never returns, and ignores its cancel: the worst a tool can do.
    Hang,
    Run,
}

/// A tool named `name` that does `does`.
struct Odd(&'static str, Does);

fn odd(name: &'static str, does: Does) -> Tools {
    Tools::from_iter([ToolRef::new(Odd(name, does))])
}

#[async_trait]
impl Tool for Odd {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> String {
        "a test tool".into()
    }
    fn parameters(&self) -> Value {
        json!({"type": "object"})
    }
    fn kind(&self) -> &str {
        "test"
    }
    async fn execute(&self, _: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        match self.1 {
            Does::Panic => panic!("a tool bug"),
            Does::Hang => std::future::pending().await,
            Does::Run => Ok(ToolOutput::text("ran")),
        }
    }
}

/// Nobody at the prompt: an ask is never answered.
struct Nobody;

#[async_trait]
impl Prompter for Nobody {
    async fn prompt(&self, _: &ApprovalRequest) -> ApprovalAnswer {
        std::future::pending().await
    }
}

/// A shell tool behind the real approval mod and gate (its default timeout).
fn gated_shell() -> Tools {
    let gate = ApprovalGate::new(Nobody);
    let env = ModEnv::new("/p", WorkspaceMode::Real, gate.mod_ui(|_| {}));
    let mods = Mods::new(env, [ApprovalMod::new().with_shell_tools(["Shell"])]);
    ModTools::wrap(&mods, odd("Shell", Does::Run))
}
