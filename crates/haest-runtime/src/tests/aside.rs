//! A peer reaches the conversation's background work while a turn runs:
//! it stops a subagent, writes to one, stops a job, and hears why when
//! there is nothing by that name.

use std::{sync::Arc, time::Duration};

use haest_core::{fs::MemFs, tool::ToolContext};
use haest_session::{Control, Input, SessionError, start};
use haest_settings::Settings;
use haest_tools::{AgentDirectory, AgentRef, JobHub, NewJob, NoInbox, SpawnInput};
use haest_workspace::RealWorkspace;
use tokio_util::sync::CancellationToken;

use super::{
    hardcoded,
    session::{Hang, built},
};

/// Waits until `done` holds; panics after 10 s.
async fn eventually(what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), wait).await;
    waited.unwrap_or_else(|_| panic!("{what} never happened"));
}

/// `control` answered within 5 s, while a turn runs.
async fn at_once(
    session: &haest_session::SessionHandle<crate::Runtime<crate::HubUi>>,
    control: Control,
) -> Result<(), SessionError> {
    let answered = tokio::time::timeout(Duration::from_secs(5), session.control(control)).await;
    answered.expect("the control waited for the turn")
}

#[tokio::test]
async fn a_peer_stops_and_writes_to_the_background_work_while_a_turn_runs() {
    let fs = Arc::new(MemFs::new());
    let hub = haest_session::Hub::new("s1");
    let settings = Settings {
        agents: true,
        ..hardcoded()
    };
    let mut rt = built(&fs, settings, Hang, &hub).await;
    let spawn = SpawnInput::new("go")
        .with_name("helper")
        .with_description("wait on the model")
        .with_background(true);
    let agents = rt.subagents().clone();
    (agents
        .spawn(&AgentRef::main(), spawn, &CancellationToken::new())
        .await)
        .unwrap();
    let jobs = JobHub::new(NoInbox);
    let ctx = ToolContext::new(
        std::env::temp_dir(),
        RealWorkspace::new(std::env::vars().collect()),
    );
    let job = jobs.start(NewJob::new("sleep 30"), &ctx).unwrap();
    rt.jobs = Some(jobs.clone());
    let session = start(rt, hub);
    // Main's turn waits on its model call for good.
    session.submit(Input::human("hello")).unwrap();

    let write = Control::MessageAgent {
        name: "helper".into(),
        text: "use the cache".into(),
        from: Some("Ana".into()),
        origin: haest_wire::Origin::Human,
    };
    at_once(&session, write).await.unwrap();
    at_once(&session, Control::StopAgent("helper".into()))
        .await
        .unwrap();
    eventually("the subagent stopping", || agents.running().is_empty()).await;
    at_once(&session, Control::StopJob(job.id.clone()))
        .await
        .unwrap();
    eventually("the job ending", || jobs.running().is_empty()).await;

    // Nothing by that name now: refused, and said why.
    for gone in [
        Control::StopAgent("helper".into()),
        Control::StopJob(job.id.clone()),
        Control::MessageAgent {
            name: "nobody".into(),
            text: "hi".into(),
            from: None,
            origin: haest_wire::Origin::Human,
        },
    ] {
        let refused = at_once(&session, gone).await;
        assert!(
            matches!(refused, Err(SessionError::Control { .. })),
            "{refused:?}"
        );
    }
    session.close().await;
}

/// Who a subagent reads a peer's message is from: the person when a
/// person's connection sent it, else an agent, never the person.
#[test]
fn a_peer_s_message_reads_as_its_origin_s() {
    use haest_tools::Sender;
    use haest_wire::Origin;

    use crate::aside::sender;
    assert_eq!(
        sender(Origin::Human, Some("Ana")),
        Sender::Person("Ana".into())
    );
    assert!(matches!(sender(Origin::Human, None), Sender::Person(_)));
    assert_eq!(
        sender(Origin::Agent, Some("Ana")),
        Sender::Agent("Ana".into())
    );
    assert!(matches!(sender(Origin::Agent, None), Sender::Agent(_)));
}

/// A peer that is no person and names itself main reads as a peer agent:
/// only main (and the person) may reopen a subagent kept after a cap, so
/// no peer speaks as main.
#[test]
fn a_peer_that_names_itself_main_reads_as_a_peer() {
    use haest_tools::{MAIN_AGENT, Sender};
    use haest_wire::Origin;

    use crate::aside::sender;
    assert_eq!(
        sender(Origin::Agent, Some(MAIN_AGENT)),
        Sender::Agent("peer".into())
    );
}
