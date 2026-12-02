//! Input on its way into the running turn ([`Steering`]), and when it went
//! in ([`Steer`]): a person's through the rewriter first, in the order it
//! came.

use std::{
    collections::VecDeque,
    sync::atomic::{AtomicUsize, Ordering},
};

use futures::{StreamExt, stream::FuturesOrdered};
use haest_core::{AgentControl, StopReason, TurnOutcome};
use haest_wire::Origin;

use super::Waiter;
use crate::{BoxFuture, Input, RewritePromptRef};

/// Input steered into the running turn: it landed if a user message entered
/// history after it was steered.
pub(super) struct Steer {
    /// User messages the turn had emitted when it was steered.
    pub(super) at: usize,
    pub(super) human: bool,
    pub(super) done: Option<Waiter>,
}

/// Input on its way into the running turn: a person's through the rewriter
/// first. They go in in the order they came.
#[derive(Default)]
pub(super) struct Steering {
    /// Each input as the turn should read it.
    inputs: FuturesOrdered<BoxFuture<'static, Input>>,
    /// Who waits for each, in the same order.
    waiters: VecDeque<Option<Waiter>>,
}

impl Steering {
    /// `input` on its way in: a person's through `rewriter`.
    pub(super) fn push(
        &mut self,
        rewriter: Option<RewritePromptRef>,
        mut input: Input,
        done: Option<Waiter>,
    ) {
        self.inputs.push_back(Box::pin(async move {
            if let (Some(rewriter), Origin::Human) = (rewriter, input.origin) {
                input.text = rewriter.rewrite_prompt(&input.text).await;
            }
            input
        }));
        self.waiters.push_back(done);
    }

    /// The next input ready to go in, and who waits for it. Cancel-safe:
    /// dropped at its await, it took nothing.
    pub(super) async fn next(&mut self) -> Option<(Input, Option<Waiter>)> {
        let input = self.inputs.next().await?;
        Some((input, self.waiters.pop_front().flatten()))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.inputs.is_empty()
    }

    /// What is still being rewritten never goes in: who waits for it hears
    /// it ended aborted. (Dropped instead, they read Closed.)
    pub(super) fn stop(self) {
        for waiter in self.waiters.into_iter().flatten() {
            let _ = waiter.send(Ok(TurnOutcome::new(StopReason::Aborted)));
        }
    }
}

/// Steer `input` in, and note when.
pub(super) fn steer(
    control: &AgentControl,
    users: &AtomicUsize,
    input: Input,
    done: Option<Waiter>,
) -> Steer {
    control.steer(input.text);
    Steer {
        at: users.load(Ordering::Relaxed),
        human: input.origin == Origin::Human,
        done,
    }
}
