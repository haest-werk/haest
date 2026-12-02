//! A rewind between turns reaches the conversation, a refusal keeps its
//! code for the wire, a conversation that keeps no session refuses it, and
//! an event the conversation numbered names its message in its frame.

use async_trait::async_trait;
use haest_core::{AgentControl, EventSink, TurnOutcome, error::BoxError, session::RewindError};

use super::*;
use crate::{Driven, DrivenStatus};

/// An agent that numbers each user and assistant event it emits, from 1,
/// and records every rewind it takes.
struct Numbers {
    agent: Agent,
    numbered: u64,
    rewound: Arc<Mutex<Vec<u64>>>,
}

/// The agent's sink, numbering on the way out.
struct Numbering<'a> {
    numbered: &'a mut u64,
    sink: &'a mut dyn EventSink,
}

impl EventSink for Numbering<'_> {
    fn emit(&mut self, ev: LoopEvent) {
        if matches!(ev, LoopEvent::User { .. } | LoopEvent::Assistant { .. }) {
            *self.numbered += 1;
            self.sink.emit_numbered(ev, *self.numbered);
        } else {
            self.sink.emit(ev);
        }
    }
}

#[async_trait]
impl Driven for Numbers {
    fn control(&self) -> AgentControl {
        self.agent.control()
    }
    async fn run(&mut self, input: &str, sink: &mut dyn EventSink) -> TurnOutcome {
        let mut numbering = Numbering {
            numbered: &mut self.numbered,
            sink,
        };
        self.agent.run(input, &mut numbering).await
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    fn status(&self) -> DrivenStatus {
        Driven::status(&self.agent)
    }
    fn set_model_spec(&mut self, spec: &str) -> Result<(), BoxError> {
        Driven::set_model_spec(&mut self.agent, spec)
    }
    fn set_effort(&mut self, effort: Option<Effort>) {
        self.agent.set_effort(effort);
    }
    async fn clear(&mut self) -> Result<(), BoxError> {
        self.agent.replace_history(Vec::new());
        Ok(())
    }
    async fn rewind(&mut self, number: u64) -> Result<(), RewindError> {
        if number == 0 || number > self.numbered {
            return Err(RewindError::UnknownMessage { number });
        }
        self.rewound.lock().unwrap().push(number);
        Ok(())
    }
}

#[tokio::test]
async fn a_numbered_event_names_its_message_and_a_rewind_reaches_the_conversation() {
    let model = ScriptedProvider::new([text_answer("one")]);
    let rewound = Arc::new(Mutex::new(Vec::new()));
    let numbers = Numbers {
        agent: agent(&model, Tools::default()),
        numbered: 0,
        rewound: rewound.clone(),
    };
    let hub = hub();
    let mut frames = hub.subscribe(0);
    let session = start(numbers, hub);
    let end = within(session.turn(Input::human("first"))).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);

    let mut named = Vec::new();
    while let Ok(Some(frame)) =
        tokio::time::timeout(Duration::from_millis(100), frames.recv()).await
    {
        match frame.body.as_loop() {
            Some(LoopEvent::User { .. }) => named.push(("user", frame.msg)),
            Some(LoopEvent::Assistant { .. }) => named.push(("assistant", frame.msg)),
            Some(LoopEvent::TurnEnd { .. }) => named.push(("turn_end", frame.msg)),
            _ => {}
        }
    }
    assert_eq!(
        named,
        [
            ("user", Some(1)),
            ("assistant", Some(2)),
            ("turn_end", None)
        ]
    );

    within(session.control(Control::Rewind(1))).await.unwrap();
    assert_eq!(*rewound.lock().unwrap(), [1]);

    let refused = within(session.control(Control::Rewind(9))).await;
    let err = refused.expect_err("no message 9");
    assert_eq!(err.code(), Some(haest_wire::UNKNOWN_MESSAGE), "{err:?}");
    assert!(matches!(
        err,
        SessionError::Rewind(RewindError::UnknownMessage { number: 9 })
    ));
    session.close().await;
}

/// A bare agent keeps no session file: nothing to cut, so it refuses, and
/// the conversation goes on.
#[tokio::test]
async fn a_conversation_with_no_session_file_refuses_a_rewind() {
    let model = ScriptedProvider::new([text_answer("still here")]);
    let session = start(agent(&model, Tools::default()), hub());
    let refused = within(session.control(Control::Rewind(1))).await;
    assert!(
        matches!(refused, Err(SessionError::Rewind(RewindError::NoSession))),
        "{refused:?}"
    );
    let end = within(session.turn(Input::human("go on"))).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    session.close().await;
}
