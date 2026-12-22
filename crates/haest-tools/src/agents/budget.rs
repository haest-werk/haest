//! Subagent budgets, opt-in (`subagent_budgets`): the Agent tool's
//! `budget {usd, minutes}`, and SendMessage's for a resume. Each value only
//! tightens the caps (`capped`), or for main is taken as asked (`main`);
//! the time must fit what is left of the caller's turn; the USD is held on
//! the conversation's ledger while the subagent runs, so subagents running
//! together fit the budget together. Every fit decision is here.

use std::time::Duration;

use haest_core::{
    __private::{budget_left, usd_asked},
    ledger::{Hold, Ledger},
    tool::{JsonMap, ToolContext, ToolError},
};
use serde_json::{Value, json};

use super::{AgentError, AgentRef, HumanUsd, run::wall_clock};

/// One subagent's budget: its spend and its wall clock. 0 (or a zero
/// duration) is no cap. Minutes exist only in the Agent tool's parameter.
///
/// # Examples
///
/// A host's own directory gets the call's budget already within its caps
/// ([`AgentToolOptions::with_budget_caps`](super::AgentToolOptions::with_budget_caps)).
///
/// ```
/// use std::{sync::mpsc, time::Duration};
///
/// use async_trait::async_trait;
/// use haest_core::{tool::{ToolContext, input}, workspace::ShutWorkspace};
/// use haest_tools::{
///     AgentDirectory, AgentError, AgentMessage, AgentRef, AgentToolOptions, SpawnInput,
///     SpawnOutcome, SubagentBudget, agent_tools,
/// };
/// use serde_json::json;
/// use tokio_util::sync::CancellationToken;
///
/// /// Runs a subagent elsewhere, and tells the host the budget it ran under.
/// struct Remote(mpsc::Sender<Option<SubagentBudget>>);
///
/// #[async_trait]
/// impl AgentDirectory for Remote {
///     async fn spawn(&self, _: &AgentRef, input: SpawnInput, _: &CancellationToken) -> Result<SpawnOutcome, AgentError> {
///         let _ = self.0.send(input.budget); // the host runs it under this
///         Ok(SpawnOutcome::new("done", 0.0))
///     }
///     fn deliver(&self, message: AgentMessage) -> Result<String, AgentError> {
///         Err(AgentError::Refused(format!("{} is not running", message.to)))
///     }
///     fn stop(&self, _: &str) -> bool {
///         false
///     }
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), haest_core::error::BoxError> {
/// let (remote, budgets) = mpsc::channel();
/// let caps = SubagentBudget { usd: 0.5, time: Duration::from_secs(300) };
/// let opts = AgentToolOptions::default().with_budget_caps(caps);
/// let agent = agent_tools(Remote(remote), AgentRef::main(), opts)[0].clone();
/// assert!(agent.parameters()["properties"].get("budget").is_some());
///
/// // The model asks for more money than the cap and less time: it gets the cap and its time.
/// let call = json!({"description": "d", "prompt": "p", "budget": {"usd": 9, "minutes": 2}});
/// agent.execute(input(call)?, &ToolContext::new("/", ShutWorkspace)).await?;
/// let got = budgets.try_recv()?.ok_or("no budget")?;
/// assert_eq!(got, SubagentBudget { usd: 0.5, time: Duration::from_secs(120) });
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubagentBudget {
    /// Its spend in USD.
    pub usd: f64,
    /// Its wall clock.
    pub time: Duration,
}

/// How far a budget may go: within the per-agent caps, or above them (main
/// under `subagent_budgets = main`). A USD cap the human typed is never passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    Within,
    /// Above the time cap only: the USD cap is the human's own.
    AboveTime,
    Above,
}

impl Reach {
    /// `may_exceed`: main's, under `subagent_budgets = main`.
    pub(super) fn of(may_exceed: bool, human: Option<HumanUsd>) -> Self {
        match human {
            _ if !may_exceed => Self::Within,
            Some(human) if human.usd > 0.0 => Self::AboveTime,
            _ => Self::Above,
        }
    }

    fn above_usd(self) -> bool {
        self == Self::Above
    }

    fn above_time(self) -> bool {
        self != Self::Within
    }
}

/// Whose `budget` parameter: the Agent tool's, for a spawn, or
/// SendMessage's, for a subagent it reopens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Param {
    Spawn,
    Reopen,
}

/// What is left of the caller's turn, and the setting that caps it.
#[derive(Debug, Clone, Copy)]
pub(super) struct TurnLeft {
    /// None: no time cap.
    pub time: Option<Duration>,
    pub setting: &'static str,
}

impl TurnLeft {
    /// `me`'s turn as `ctx` has it: main's (depth 0) is capped by
    /// `max_turn_minutes`, a subagent's by its own time.
    pub(super) fn of(me: &AgentRef, ctx: &ToolContext) -> Self {
        let setting = if me.depth == 0 {
            "max_turn_minutes"
        } else {
            "subagent_minutes"
        };
        Self {
            time: ctx.turn_time_left(),
            setting,
        }
    }
}

/// The `budget` parameter, as the model reads it: within `caps`, or above
/// them any amount (`reach`); the Agent tool's or SendMessage's (`param`).
/// A cap of 0 is none: its value is any amount, and the model is told when
/// leaving it out is refused ([`hold`], [`of_call`]).
pub(super) fn schema(caps: &SubagentBudget, reach: Reach, param: Param) -> Value {
    let (what, noun) = match param {
        Param::Reopen => (
            "its new turn, when this message resumes a subagent that ended",
            "a resume",
        ),
        Param::Spawn => ("this subagent", "a spawn"),
    };
    let value = |key: &str, cap: Option<String>, above: bool, uncapped: &str| match (cap, above) {
        (Some(cap), false) => format!("{key} at most {cap} ({cap} when absent)"),
        (Some(cap), true) => format!("{key} any amount ({cap} when absent)"),
        (None, _) => format!("{key} any amount, no cap when absent ({uncapped})"),
    };
    let usd = (caps.usd > 0.0).then(|| format!("${}", caps.usd));
    let usd = value(
        "usd",
        usd,
        reach.above_usd(),
        &format!(
            "name one: {noun} with no spend cap is refused while the conversation has a budget"
        ),
    );
    let time = (!caps.time.is_zero()).then(|| wall_clock(caps.time));
    let minutes = value(
        "minutes",
        time,
        reach.above_time(),
        "name one when your own turn has a time cap: one with none is refused then",
    );
    json!({
        "type": "object",
        "description": format!("Caps for {what} (optional): {usd}; {minutes}. Its spend is held from the conversation's budget while it runs, and its time must fit what is left of your turn; {noun} that does not fit is refused with what is left."),
        "properties": {
            "usd": {"type": "number", "description": "Its spend, in USD"},
            "minutes": {"type": "number", "description": "Its wall clock, in minutes"}
        }
    })
}

/// `asked` within `cap`, or as asked above it (`above`): a cap of 0 (no
/// cap) leaves `asked` as it is; no `asked` is the cap.
fn tighten(asked: Option<f64>, cap: f64, above: bool) -> f64 {
    match asked {
        Some(a) if cap > 0.0 && !above => a.min(cap),
        Some(a) => a,
        None => cap,
    }
}

/// `budget` as its caller may have it, value by value: within `caps`, or
/// as asked above them (`reach`); a 0 in `budget` is absent: the cap.
pub(super) fn fit(budget: SubagentBudget, caps: &SubagentBudget, reach: Reach) -> SubagentBudget {
    let usd = (budget.usd > 0.0).then_some(budget.usd);
    let secs = (!budget.time.is_zero()).then_some(budget.time.as_secs_f64());
    let time = tighten(secs, caps.time.as_secs_f64(), reach.above_time());
    SubagentBudget {
        usd: tighten(usd, caps.usd, reach.above_usd()),
        time: Duration::try_from_secs_f64(time).unwrap_or(budget.time),
    }
}

/// The USD cap now of a subagent that started under a temporary `started`
/// with `own`: what it asked for as the cap in force (`cap`) allows, else
/// that cap.
pub(super) fn usd_now(own: f64, started: f64, cap: f64, reach: Reach) -> f64 {
    let asked = (own > 0.0 && own != started).then_some(own);
    tighten(asked, cap, reach.above_usd())
}

/// A positive number under `budget.<key>`, or None when absent.
fn positive(budget: &JsonMap, key: &str) -> Result<Option<f64>, ToolError> {
    match budget.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() && n > 0.0 => Ok(Some(n)),
            _ => Err(ToolError::Input(format!(
                "budget.{key} must be a number above 0"
            ))),
        },
    }
}

/// The call's `budget` as [`fit`] takes it (the caps themselves when it
/// names none), refused when its time does not fit `left`, what is left of
/// the caller's turn.
pub(super) fn of_call(
    input: &JsonMap,
    caps: &SubagentBudget,
    reach: Reach,
    left: TurnLeft,
) -> Result<SubagentBudget, ToolError> {
    let budget = match input.get("budget") {
        None | Some(Value::Null) => JsonMap::new(),
        Some(Value::Object(b)) => b.clone(),
        Some(_) => {
            return Err(ToolError::Input(
                "budget must be an object: {\"usd\": ..., \"minutes\": ...}".into(),
            ));
        }
    };
    let minutes = positive(&budget, "minutes")?;
    let asked = SubagentBudget {
        usd: positive(&budget, "usd")?.unwrap_or(0.0),
        time: minutes
            .and_then(|m| Duration::try_from_secs_f64(m * 60.0).ok())
            .unwrap_or(Duration::ZERO),
    };
    let asked = fit(asked, caps, reach);
    // Open question Q6, decided here and only here: a subagent whose time
    // does not fit what is left of its caller's turn is REFUSED with what is
    // left (agent-core's rule), never shrunk to fit. One with no time cap
    // fits only a turn with none.
    match left.time {
        Some(time) if asked.time.is_zero() || asked.time > time => {
            let e = AgentError::OverTime {
                asked: asked.time,
                left: time,
                setting: left.setting,
            };
            Err(ToolError::Input(e.to_string()))
        }
        _ => Ok(asked),
    }
}

/// Hold `budget.usd` on `ledger` for as long as the subagent runs (the
/// [`Hold`] gives it back when dropped); refused with what is left when it
/// does not fit. No ledger, nothing to hold. One with no spend cap fits only
/// a ledger with no USD cap.
pub(super) fn hold(
    ledger: Option<&Ledger>,
    budget: &SubagentBudget,
) -> Result<Option<Hold>, AgentError> {
    let Some(ledger) = ledger else {
        return Ok(None);
    };
    if budget.usd <= 0.0
        && let Some(available) = ledger.available()
    {
        return Err(AgentError::OverBudget {
            asked: 0.0,
            available,
        });
    }
    ledger
        .reserve(budget.usd)
        .map(Some)
        .map_err(|e| AgentError::OverBudget {
            asked: e.asked,
            available: e.available,
        })
}

/// [`hold`] for a member that ran before a stop and goes on: what it spent
/// so far is on `ledger` already, so it holds what still fits of
/// `budget.usd` (nothing when nothing does), never refused. Its own spend
/// cap still stops it at its budget.
pub(super) fn hold_resumed(ledger: Option<&Ledger>, budget: &SubagentBudget) -> Option<Hold> {
    let ledger = ledger?;
    let usd = match ledger.available() {
        Some(available) => budget.usd.min(available),
        None => budget.usd,
    };
    ledger.reserve(usd).ok()
}

/// [`AgentError::OverBudget`]'s text: the amounts as the ledger's own
/// refusal says them (what is left rounded down, since that is what fits).
pub(super) fn over_budget(asked: f64, available: f64) -> String {
    if asked <= 0.0 {
        let left = budget_left(available);
        format!(
            "a subagent with no spend cap does not fit: {left}; give it a budget of at most that"
        )
    } else {
        let (ask, left) = (usd_asked(asked), budget_left(available));
        format!("a subagent's {ask} does not fit: {left}; ask for less")
    }
}

/// [`AgentError::OverTime`]'s text.
pub(super) fn over_time(asked: Duration, left: Duration, setting: &str) -> String {
    let left = format!("{} is left of this turn ({setting})", wall_clock(left));
    if asked.is_zero() {
        format!(
            "a subagent with no time cap does not fit: {left}; give it a budget of at most that"
        )
    } else {
        format!(
            "a subagent's {} does not fit: {left}; ask for less",
            wall_clock(asked)
        )
    }
}
