//! Which tool calls of one model response may run at the same time.
//!
//! A model that asks for five Reads in one response waits for five round trips
//! when they run one by one. Calls run together only when that cannot change
//! the answer: every call in the batch is `read_only` (nothing it does is seen by
//! another), and the batch never reorders around a write -- a write is a batch of
//! one, so "Read, Edit, Read" still reads the edited file the second time.
//!
//! An unknown tool name is a batch of one too -- it answers with an error anyway.
//!
//! The loop runs every model response's calls through [`run_tool_batches`],
//! which delivers each [`Answer`] to the turn's [`Delivery`] in call order.
//! [`tool_batches`] is the split alone.

use std::{io, time::Instant};

use futures::{StreamExt, stream::FuturesOrdered};

use crate::{
    agent::Delivery,
    messages::{ToolCall, Usage},
    run::RecordError,
    session::INTERRUPTED,
    tool::{Attempt, ResumeCall, ToolContext, ToolOutput},
    tool_exec::{ToolIndex, fold_spend, run_call},
};

/// `calls` split into consecutive batches, in call order.
///
/// A run of calls to read-only tools ([`Tool::read_only`](crate::Tool::read_only))
/// is one batch; every other call, and every call to a name `tools` does
/// not know, is a batch of its own.
pub(crate) fn tool_batches<'c>(calls: &'c [ToolCall], tools: &ToolIndex) -> Vec<Vec<&'c ToolCall>> {
    let mut out: Vec<Vec<&ToolCall>> = Vec::new();
    let mut open = false;
    for call in calls {
        if !tools.get(&call.name).is_some_and(|t| t.read_only()) {
            open = false;
            out.push(vec![call]);
            continue;
        }
        match out.last_mut() {
            Some(batch) if open => batch.push(call),
            _ => {
                open = true;
                out.push(vec![call]);
            }
        }
    }
    out
}

/// The context room each call of a batch may fill: shared, so N parallel Reads
/// together stay under the cap.
fn room_share(room: Option<u64>, batch_size: usize) -> Option<u64> {
    room.map(|r| r / batch_size.max(1) as u64)
}

/// A call's answer replaced before it runs: the explicit-end policy's
/// rejection of an `EndTurn` that was not the answer's only call.
#[derive(Debug, Clone)]
pub(crate) struct Replacement {
    /// The calls to answer without running.
    pub(crate) call_ids: Vec<String>,
    /// What it is answered with.
    pub(crate) output: ToolOutput,
}

/// One finished tool call, as [`run_tool_batches`] delivers it.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
    /// The call.
    pub(crate) call: ToolCall,
    /// What it produced, already spilled to a file if it was too big.
    pub(crate) output: ToolOutput,
    /// From the start of the call's batch to its answer.
    pub(crate) duration_ms: u64,
}

/// Whether `call` runs a tool with side effects: a tool `tools` knows that is
/// not read-only. An unknown name runs nothing.
fn has_effects(tools: &ToolIndex, call: &ToolCall) -> bool {
    tools.get(&call.name).is_some_and(|t| !t.read_only())
}

/// [`Delivery::before_effects`], awaited when one of `calls` has side
/// effects. It can outlast the time cap or see a suspend: the caller asks
/// [`Delivery::stopped`] again before the calls run.
async fn saved_first(
    calls: &[&ToolCall],
    tools: &ToolIndex,
    to: &mut Delivery<'_>,
) -> io::Result<()> {
    if calls.iter().any(|c| has_effects(tools, c)) {
        return to.before_effects().await;
    }
    Ok(())
}

/// Run `calls` batch by batch and deliver every answer in CALL order -- history,
/// the guard's repeat count and the transcript all read them that way -- each one
/// as soon as every call before it has answered. A tool's own spend is folded
/// into `usage` as its answer is delivered.
///
/// Each call gets a clone of `ctx` with its own call id and its share of
/// [`Delivery::room`]. Every call is answered, failures and panics included; a
/// call that starts after `ctx.cancel()` fired is answered as interrupted
/// without running. No batch starts once [`Delivery::stopped`] (a call
/// waits, a suspend, the time cap): its calls are left with no result, and
/// so is a call whose answer asks it after a suspend
/// ([`ToolOutput::open_if_suspended`]). Before a batch that holds a call
/// with side effects, [`Delivery::before_effects`] is awaited; when the
/// run's records did not land, the batch is answered as not run.
pub(crate) async fn run_tool_batches(
    calls: &[ToolCall],
    tools: &ToolIndex,
    ctx: &ToolContext,
    usage: &mut Usage,
    to: &mut Delivery<'_>,
    replacing: Option<&Replacement>,
) {
    for batch in tool_batches(calls, tools) {
        if to.stopped() {
            break;
        }
        let saved = saved_first(&batch, tools, to).await;
        if to.stopped() {
            break;
        }
        if let Err(e) = saved {
            for call in batch {
                let output = ToolOutput::error(unsaved(&e));
                let answer = Answer {
                    call: call.clone(),
                    output,
                    duration_ms: 0,
                };
                to.answer(answer, usage);
            }
            continue;
        }
        let room = room_share(to.room(), batch.len());
        let started = Instant::now();
        let mut running: FuturesOrdered<_> = batch
            .into_iter()
            .map(|call| {
                let mut ctx = ctx.clone();
                ctx.context_room_tokens = room;
                ctx.tool_call_id = Some(call.id.clone());
                async move {
                    let output = match replacing {
                        Some(r) if r.call_ids.contains(&call.id) => r.output.clone(),
                        _ => run_call(tools, call, &ctx).await,
                    };
                    (call, output, started.elapsed().as_millis() as u64)
                }
            })
            .collect();
        while let Some((call, output, duration_ms)) = running.next().await {
            if to.leaves_open(&output) {
                continue;
            }
            fold_spend(usage, &output);
            let answer = Answer {
                call: call.clone(),
                output,
                duration_ms,
            };
            to.answer(answer, usage);
        }
    }
}

/// A call a resumed durable run answers by its tool's
/// [`on_resume_call`](crate::Tool::on_resume_call): it may have run before
/// the stop.
pub(crate) struct Redo {
    /// The call, with no result in history.
    pub(crate) call: ToolCall,
    /// What its tool said to do, or the record it could not read.
    pub(crate) how: Result<ResumeCall, RecordError>,
    /// What the call recorded before the stop: a call run again gets them
    /// ([`ToolContext::resumed_records`]).
    pub(crate) records: std::sync::Arc<[crate::run::ToolRecord]>,
}

/// Answer each of `redo` in order, one at a time: [`ResumeCall::Report`] as
/// interrupted without running (a record the tool could not read too, with
/// why), [`ResumeCall::Answer`] with the tool's answer, the others run again
/// with [`ToolContext::resumed`] set. Delivered and folded as
/// [`run_tool_batches`] does.
pub(crate) async fn redo_calls(
    redo: &[Redo],
    tools: &ToolIndex,
    ctx: &ToolContext,
    usage: &mut Usage,
    to: &mut Delivery<'_>,
) {
    for Redo { call, how, records } in redo {
        if to.stopped() {
            break;
        }
        let started = Instant::now();
        let output = match how {
            Ok(ResumeCall::Report) => ToolOutput::error(INTERRUPTED),
            Ok(ResumeCall::Answer(output)) => output.clone(),
            Err(e) => ToolOutput::error(format!("{INTERRUPTED} {}", unreadable(e))),
            Ok(ResumeCall::Rerun | ResumeCall::Lookup) => {
                let saved = saved_first(&[call], tools, to).await;
                if to.stopped() {
                    break;
                }
                match saved {
                    Ok(()) => {
                        let mut ctx = ctx.clone();
                        ctx.context_room_tokens = to.room();
                        ctx.tool_call_id = Some(call.id.clone());
                        ctx.attempt = Attempt::Resumed;
                        ctx.records = records.clone();
                        run_call(tools, call, &ctx).await
                    }
                    Err(e) => ToolOutput::error(unsaved(&e)),
                }
            }
        };
        if to.leaves_open(&output) {
            continue;
        }
        fold_spend(usage, &output);
        let answer = Answer {
            call: call.clone(),
            output,
            duration_ms: started.elapsed().as_millis() as u64,
        };
        to.answer(answer, usage);
    }
}

/// Why a call with side effects did not run: the run's records before it
/// did not land.
fn unsaved(e: &io::Error) -> String {
    format!(
        "Not run: this run's records could not be saved first ({}), and a call \
         with side effects runs only once they are.",
        crate::error::report(e)
    )
}

/// Why a call is reported: its tool could not read what it recorded.
/// What a resumed call is told when its tool could not read its records.
pub(crate) fn unreadable(e: &RecordError) -> String {
    format!(
        "Its saved state could not be read ({}).",
        crate::error::report(e)
    )
}

#[cfg(test)]
mod tests;
