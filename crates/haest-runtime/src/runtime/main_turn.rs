//! One turn of main ([`main_turn`]): a durable run when the conversation's
//! turns are durable (feature `durable`, the setting on), else a plain one.

use haest_core::{Agent, EventSink, TurnOutcome};
use haest_tools::JobHub;

#[cfg(feature = "durable")]
use crate::durable::Durable;
use crate::{hooks::begin_turn, main_input::MainInput};

/// One turn of main on `input`: through `durable` when the conversation's
/// turns are durable (a resumed session's unfinished turn first), else a
/// plain [`Agent::run`], which begins a turn of `jobs` here
/// ([`JobHub::begin_turn`]; a durable run begins its own, by its key).
pub(super) async fn main_turn(
    agent: &mut Agent,
    #[cfg(feature = "durable")] durable: Option<&mut Durable>,
    input: &MainInput,
    jobs: Option<&JobHub>,
    sink: &mut dyn EventSink,
) -> TurnOutcome {
    #[cfg(feature = "durable")]
    if let Some(durable) = durable {
        return durable.turn(agent, input, jobs, sink).await;
    }
    begin_turn(jobs, None);
    agent.run(input.input().clone(), sink).await
}
