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

use super::{Waiter, give_back::unread};
use crate::{BoxFuture, Input, RewritePromptRef};

/// Input steered into the running turn: it landed if a user message entered
/// history after it was steered.
pub(super) struct Steer {
    /// User messages the turn had emitted when it was steered.
    pub(super) at: usize,
    /// A person's input, as it was steered: what to withdraw if the person
    /// stops before the turn reads it.
    pub(super) human: Option<String>,
    pub(super) done: Option<Waiter>,
}

/// Input on its way into the running turn: a person's through the rewriter
/// first. They go in in the order they came.
#[derive(Default)]
pub(super) struct Steering {
    /// Each input as the turn should read it.
    inputs: FuturesOrdered<BoxFuture<'static, Input>>,
    /// Each one's sender, in the same order.
    entries: VecDeque<Entry>,
}

/// Who sent an input on its way in, and who waits for it.
struct Entry {
    human: bool,
    done: Option<Waiter>,
    /// The person stopped first: it never goes in, and its rewrite, when it
    /// ends, is dropped.
    given_back: bool,
}

impl Steering {
    /// `input` on its way in: a person's through `rewriter`.
    pub(super) fn push(
        &mut self,
        rewriter: Option<RewritePromptRef>,
        mut input: Input,
        done: Option<Waiter>,
    ) {
        let human = input.origin == Origin::Human;
        self.inputs.push_back(Box::pin(async move {
            if let (Some(rewriter), true) = (rewriter, human) {
                input.text = rewriter.rewrite_prompt(&input.text).await;
            }
            input
        }));
        self.entries.push_back(Entry {
            human,
            done,
            given_back: false,
        });
    }

    /// The next input ready to go in, and who waits for it. Cancel-safe:
    /// dropped at its await, it took nothing.
    pub(super) async fn next(&mut self) -> Option<(Input, Option<Waiter>)> {
        loop {
            let input = self.inputs.next().await?;
            let entry = self.entries.pop_front()?;
            if !entry.given_back {
                return Some((input, entry.done));
            }
        }
    }

    /// Nothing more goes in.
    pub(super) fn is_empty(&self) -> bool {
        self.entries.iter().all(|e| e.given_back)
    }

    /// The person stopped: their input still being rewritten never goes
    /// in, and who waits for it reads [`SessionError::Unread`](crate::SessionError::Unread)
    /// at once. True when there was some.
    pub(super) fn give_back(&mut self) -> bool {
        let mut given = false;
        for entry in (self.entries.iter_mut()).filter(|e| e.human && !e.given_back) {
            unread(entry.done.take());
            entry.given_back = true;
            given = true;
        }
        given
    }

    /// What is still being rewritten never goes in: the person's is given
    /// back, and who waits for another program's hears it ended aborted.
    /// (Dropped instead, they read Closed.)
    pub(super) fn stop(mut self) {
        self.give_back();
        for waiter in self.entries.into_iter().filter_map(|e| e.done) {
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
    let human = (input.origin == Origin::Human).then(|| input.text.clone());
    control.steer(input.text);
    Steer {
        at: users.load(Ordering::Relaxed),
        human,
        done,
    }
}
