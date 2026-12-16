//! A rewind between turns reaches the conversation and every peer hears
//! of it, a refusal keeps its code for the wire, a conversation that keeps
//! no session refuses it, and a message the conversation numbered carries
//! its number in its frame and in the history.

use async_trait::async_trait;
use haest_core::{
    AgentControl, EventSink, InputPart, TurnInput, TurnOutcome, error::BoxError,
    session::RewindError,
};
use haest_wire::{OTHER_SESSION, TURN_OPEN, UNKNOWN_MESSAGE};

use super::*;
use crate::{Driven, DrivenStatus};

mod order;

/// The session a [`Numbers`] conversation is on.
const SESSION: &str = "s1";

/// What a turn and a rewind asked of a [`Numbers`] conversation, in order.
type Log = Arc<Mutex<Vec<String>>>;

/// An agent that numbers each user and assistant event it emits, from 1,
/// and logs every turn and every rewind it takes.
struct Numbers {
    agent: Agent,
    numbered: u64,
    log: Log,
}

impl Numbers {
    fn new(agent: Agent) -> (Self, Log) {
        let log = Log::default();
        let numbers = Self {
            agent,
            numbered: 0,
            log: log.clone(),
        };
        (numbers, log)
    }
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
    async fn run(&mut self, input: TurnInput, sink: &mut dyn EventSink) -> TurnOutcome {
        let text: Vec<&str> = input.parts().iter().map(InputPart::text).collect();
        self.log
            .lock()
            .unwrap()
            .push(format!("turn {}", text.join("\n\n")));
        let mut numbering = Numbering {
            numbered: &mut self.numbered,
            sink,
        };
        self.agent.run(input, &mut numbering).await
    }
    fn history(&self) -> Vec<Message> {
        self.agent.history().to_vec()
    }
    /// The user and assistant messages, as they were numbered.
    fn numbers_of(&self, history: &[Message]) -> Vec<Option<u64>> {
        let mut numbered = 0;
        (history.iter())
            .map(|m| match m {
                Message::User(_) | Message::Assistant(_) => {
                    numbered += 1;
                    Some(numbered)
                }
                _ => None,
            })
            .collect()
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
    async fn rewind(&mut self, session: &str, number: u64) -> Result<u64, RewindError> {
        if session != SESSION {
            let (asked, current) = (session.to_string(), SESSION.to_string());
            return Err(RewindError::OtherSession { asked, current });
        }
        if number == 0 || number > self.numbered {
            return Err(RewindError::UnknownMessage { number });
        }
        self.log.lock().unwrap().push(format!("rewind {number}"));
        Ok(number)
    }
}

/// A rewind to message `to` of `session`.
fn rewind(session: &str, to: u64) -> Control {
    Control::Rewind {
        session: session.to_string(),
        to,
    }
}

#[tokio::test]
async fn a_numbered_event_names_its_message_and_a_rewind_reaches_the_conversation() {
    let model = ScriptedProvider::new([text_answer("one")]);
    let (numbers, log) = Numbers::new(agent(&model, Tools::default()));
    let hub = hub();
    let mut frames = hub.subscribe(0);
    let session = start(numbers, hub);
    let end = within(session.turn(Input::human("first"))).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);

    let named: Vec<_> = (until(&mut frames, turn_end).await.iter())
        .filter_map(|frame| match frame.body.as_loop() {
            Some(LoopEvent::User { .. }) => Some(("user", frame.msg)),
            Some(LoopEvent::Assistant { .. }) => Some(("assistant", frame.msg)),
            Some(LoopEvent::TurnEnd { .. }) => Some(("turn_end", frame.msg)),
            _ => None,
        })
        .collect();
    assert_eq!(
        named,
        [
            ("user", Some(1)),
            ("assistant", Some(2)),
            ("turn_end", None)
        ]
    );
    let history = within(session.history()).await.unwrap();
    assert_eq!(history.numbers, [Some(1), Some(2)]);

    within(session.control(rewind(SESSION, 1))).await.unwrap();
    assert_eq!(*log.lock().unwrap(), ["turn first", "rewind 1"]);
    let seen = until(&mut frames, |f| {
        matches!(f.body, Body::Wire(Outbound::Rewound { .. }))
    })
    .await;
    let told = Outbound::Rewound {
        session: SESSION.into(),
        to: 1,
    };
    assert!(
        matches!(&seen.last().unwrap().body, Body::Wire(cut) if *cut == told),
        "{seen:?}"
    );
    session.close().await;
}

/// Each refusal carries its code, and cuts nothing.
#[tokio::test]
async fn a_refused_rewind_says_why_in_its_code_and_cuts_nothing() {
    let model = ScriptedProvider::new([text_answer("one")]);
    let (numbers, log) = Numbers::new(agent(&model, Tools::default()));
    let session = start(numbers, hub());
    let _ = within(session.turn(Input::human("first"))).await.unwrap();

    for (asked, code) in [
        (rewind(SESSION, 9), UNKNOWN_MESSAGE),
        (rewind("s0", 1), OTHER_SESSION),
    ] {
        let err = within(session.control(asked)).await.expect_err("refused");
        assert_eq!(err.code(), Some(code), "{err:?}");
    }
    assert_eq!(*log.lock().unwrap(), ["turn first"]);
    let open = SessionError::Rewind(RewindError::TurnOpen);
    assert_eq!(open.code(), Some(TURN_OPEN));
    session.close().await;
}

/// A bare agent keeps no session file: nothing to cut, so it refuses, and
/// the conversation goes on.
#[tokio::test]
async fn a_conversation_with_no_session_file_refuses_a_rewind() {
    let model = ScriptedProvider::new([text_answer("still here")]);
    let session = start(agent(&model, Tools::default()), hub());
    let refused = within(session.control(rewind(SESSION, 1))).await;
    assert!(
        matches!(refused, Err(SessionError::Rewind(RewindError::NoSession))),
        "{refused:?}"
    );
    let end = within(session.turn(Input::human("go on"))).await.unwrap();
    assert_eq!(end.stop_reason, StopReason::EndTurn);
    session.close().await;
}
