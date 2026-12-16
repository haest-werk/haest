//! Input on its way into the running turn ([`Steering`]), and its receipt
//! once it went in ([`Steer`]): a person's through the rewriter first, in
//! the order it came.

use std::collections::VecDeque;

use futures::{
    FutureExt as _, StreamExt,
    future::{AbortHandle, abortable},
    stream::FuturesOrdered,
};
use haest_core::{AgentControl, SteerId};
use haest_wire::Origin;

use super::{Waiter, give_back::unread};
use crate::{BoxFuture, Driven, Input, RewritePromptRef};

/// Input steered into the running turn, under the receipt the control gave
/// it: once the turn returned, it was read if the control no longer holds
/// it ([`AgentControl::is_queued`]).
pub(super) struct Steer {
    pub(super) id: SteerId,
    /// A person's: given back if the person stops before the turn reads it.
    pub(super) human: bool,
    /// A turn's own input that turn left unread, steered again to run next
    /// ([`settle`](super::settle::settle)). Another program's passed the
    /// gate already: it runs as it is, not through the gate again. Left
    /// unread once more with no stop, it is not run a third time.
    pub(super) again: bool,
    /// Who waits for it.
    pub(super) done: Vec<Waiter>,
}

/// Input on its way into the running turn: a person's through the rewriter
/// first. They go in in the order they came.
pub(super) struct Steering {
    /// Each input as the turn should read it; None for one given back,
    /// whose rewrite was dropped where it waited.
    inputs: FuturesOrdered<BoxFuture<'static, Option<Input>>>,
    /// Each one's sender, in the same order.
    entries: VecDeque<Entry>,
    /// The conversation takes input sent during the turn into it
    /// ([`Driven::steers_input`]), as it said
    /// when the turn began; else that input waits for the turn's end.
    on: bool,
}

/// Who sent an input on its way in, and who waits for it.
struct Entry {
    human: bool,
    done: Option<Waiter>,
    /// Stops its rewrite: the person stopped first, so it never goes in.
    rewrite: AbortHandle,
    given_back: bool,
}

impl Steering {
    /// Nothing on its way in yet; `on`: input sent during the turn joins it.
    pub(super) fn new(on: bool) -> Self {
        Self {
            inputs: FuturesOrdered::new(),
            entries: VecDeque::new(),
            on,
        }
    }

    /// Input sent during the turn joins it.
    pub(super) fn on(&self) -> bool {
        self.on
    }

    /// `input` on its way in: a person's through `rewriter`.
    pub(super) fn push(
        &mut self,
        rewriter: Option<RewritePromptRef>,
        mut input: Input,
        done: Option<Waiter>,
    ) {
        let human = input.origin == Origin::Human;
        let (ready, rewrite) = abortable(async move {
            if let (Some(rewriter), true) = (rewriter, human) {
                input.text = rewriter.rewrite_prompt(&input.text).await;
            }
            input
        });
        self.inputs.push_back(Box::pin(ready.map(Result::ok)));
        self.entries.push_back(Entry {
            human,
            done,
            rewrite,
            given_back: false,
        });
    }

    /// The next input ready to go in, and who waits for it. Cancel-safe:
    /// dropped at its await, it took nothing.
    pub(super) async fn next(&mut self) -> Option<(Input, Option<Waiter>)> {
        loop {
            let input = self.inputs.next().await?;
            let entry = self.entries.pop_front()?;
            if let (Some(input), false) = (input, entry.given_back) {
                return Some((input, entry.done));
            }
        }
    }

    /// Nothing more goes in.
    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// How many inputs are still on their way in.
    pub(super) fn len(&self) -> usize {
        self.entries.iter().filter(|e| !e.given_back).count()
    }

    /// The person stopped: their input still being rewritten never goes
    /// in, its rewrite is dropped (what came after it goes on in), and who
    /// waits for it reads [`SessionError::Unread`](crate::SessionError::Unread)
    /// at once. Another program's keeps its path. True when there was some.
    pub(super) fn give_back(&mut self) -> bool {
        let mut given = false;
        for entry in (self.entries.iter_mut()).filter(|e| e.human && !e.given_back) {
            entry.rewrite.abort();
            unread(entry.done.take());
            entry.given_back = true;
            given = true;
        }
        given
    }
}

/// Steer `input` in, and keep its receipt. Another program's goes in as
/// `D` marks it ([`Driven::mark_agent_steer`]).
pub(super) fn steer<D: Driven>(
    control: &AgentControl,
    input: Input,
    done: Option<Waiter>,
) -> Steer {
    let human = input.origin == Origin::Human;
    let part = if human {
        input.text.into()
    } else {
        D::mark_agent_steer(input.text)
    };
    Steer {
        id: control.steer(part),
        human,
        again: false,
        done: done.into_iter().collect(),
    }
}
