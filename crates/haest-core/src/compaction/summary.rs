//! The summary call: the loop's last request plus one instruction (warm),
//! and a standalone request over the head when that gives no summary (cold).

use tokio_util::sync::CancellationToken;

use super::{CompactionError, SummaryPath};
use crate::{
    agent::Agent,
    deps::AgentHooks,
    messages::{Message, Usage},
    plural::counted,
    provider::{ProviderRequest, ResolvedModel},
    text_reply::{ToolCalls, ask_text},
};

const SUMMARY_PROMPT: &str = "Summarize the conversation so far so work can continue without it. Include: the user's goals and constraints, decisions made, files read or changed (with paths), commands run and their outcomes, errors hit and how they were resolved, and exactly what remains to be done next. Be specific and complete; omit pleasantries. Reply with the summary only.";

const COLD_SYSTEM: &str = "You write precise working summaries of coding sessions.";

/// haest's summary instruction, then the caller's own when it has some.
fn summary_prompt(asked: Option<&str>) -> String {
    match asked {
        Some(asked) => format!("{SUMMARY_PROMPT}\n\nFor this summary, also: {asked}"),
        None => SUMMARY_PROMPT.to_string(),
    }
}

fn warm_instruction(kept: usize, asked: Option<&str>) -> String {
    let prompt = summary_prompt(asked);
    let kept = counted(kept, "message");
    format!(
        "{prompt}\n\nDo not call any tools: answer with text only. The last {kept} will stay verbatim after your summary, so cover that part briefly."
    )
}

/// One summary call: what it cost, and its text if the reply is a summary, else why not.
pub(super) struct Summary {
    pub(super) text: Result<String, String>,
    pub(super) usage: Usage,
}

/// The reply as a summary: a whole text answer ([`ask_text`]), since a
/// fragment committed would replace the head of history with it.
async fn ask(model: &ResolvedModel, req: ProviderRequest, hooks: &dyn AgentHooks) -> Summary {
    let reply = ask_text(model, req, ToolCalls::Fragment, hooks).await;
    Summary {
        text: reply.text.map_err(|why| why.to_string()),
        usage: reply.usage,
    }
}

/// The summary of the first `cut` messages, `kept` staying after it, with
/// the caller's `asked` instructions: warm, then cold when the warm reply is
/// no summary. Each call is booked ([`Agent::spent_outside_the_loop`]) as it
/// comes back, so a compaction dropped before it ends has booked every call
/// that came back.
pub(super) async fn summarize(
    agent: &mut Agent,
    cut: usize,
    kept: usize,
    asked: Option<&str>,
    cancel: &CancellationToken,
) -> Result<(Summary, SummaryPath), CompactionError> {
    let resolved = agent
        .deps()
        .shared()
        .models()
        .resolve(agent.model_spec())
        .map_err(CompactionError::Model)?;
    let model = resolved.model().to_string();
    let prefix = agent.request_prefix(&resolved).await;
    // The cold request sends the warm one's output cap.
    let max_tokens = prefix.max_tokens;
    let mut messages = agent.sendable(&agent.history_to_send(), &model);
    messages.push(Message::user(warm_instruction(kept, asked)));
    let mut req = prefix.request(model.clone(), messages, cancel.clone());
    agent.plan_cache(&mut req);
    let warm = ask(&resolved, req, agent.deps().shared().hooks().as_ref()).await;
    agent.spent_outside_the_loop(&warm.usage);
    if warm.text.is_ok() || cancel.is_cancelled() {
        return Ok((warm, SummaryPath::Warm));
    }
    let mut messages = agent.sendable(&agent.history()[..cut], &model);
    messages.push(Message::user(summary_prompt(asked)));
    let mut req = ProviderRequest::new(model, messages)
        .with_system(COLD_SYSTEM)
        .with_cancel(cancel.clone());
    if let Some(max) = max_tokens {
        req = req.with_max_tokens(max);
    }
    // It routes where the loop's requests go: a gateway that routes by a
    // session header refuses a request without the key.
    req.routing_key = agent.routing_key().map(str::to_string);
    req.agent = agent.cache.agent.clone();
    let mut cold = ask(&resolved, req, agent.deps().shared().hooks().as_ref()).await;
    agent.spent_outside_the_loop(&cold.usage);
    if let (Err(cold_why), Err(warm_why)) = (&mut cold.text, &warm.text) {
        *cold_why = format!("{cold_why} (the warm request: {warm_why})");
    }
    // The cold call came after the warm one: both were paid for.
    cold.usage += &warm.usage;
    Ok((cold, SummaryPath::Cold))
}
