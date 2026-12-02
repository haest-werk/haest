//! What a side question costs goes on the conversation's ledger, a failed
//! call's too, and a conversation that has spent its budget asks none.

use super::{ask, user_text};
use crate::{
    agent::test_support::{Opts, agent_with},
    caps::ConversationCaps,
    ledger::{Ledger, NoLedgerHooks},
    messages::{AssistantMessage, Message, StopReason, Usage},
    side_question::SideQuestionError,
    testing::{ScriptedProvider, text_answer},
};

/// A ledger with a USD cap of `max_usd` (0: none).
fn ledger(max_usd: f64) -> Ledger {
    let caps = ConversationCaps {
        max_usd,
        ..ConversationCaps::default()
    };
    Ledger::new(caps, NoLedgerHooks)
}

fn cost(usd: f64) -> Usage {
    Usage {
        input: 10,
        cost_usd: Some(usd),
        ..Usage::default()
    }
}

/// No message is added and no hook hears of it, but what it cost goes on
/// the conversation's ledger, and the answer says what that was.
#[tokio::test]
async fn its_cost_goes_on_the_ledger_and_nothing_else_changes() {
    let mut priced = text_answer("Yes.");
    priced.usage = cost(2.0);
    let provider = ScriptedProvider::new([priced]);
    let ledger = ledger(0.0);
    let opts = Opts {
        history: vec![
            Message::user("hi"),
            Message::Assistant(text_answer("hello")),
        ],
        ledger: Some(ledger.clone()),
        ..Opts::default()
    };
    let (agent, hooks) = agent_with(&provider, opts);

    let answer = ask(&agent.view(), "did I say hi?").await.unwrap();
    assert_eq!(answer.usage, cost(2.0));
    assert_eq!(ledger.usd(), 2.0, "on the conversation's ledger");
    assert_eq!(agent.history().len(), 2);
    assert!(hooks.persisted.lock().unwrap().is_empty());
    assert!(hooks.warnings.lock().unwrap().is_empty());
}

/// A call that failed was paid for too.
#[tokio::test]
async fn a_failed_call_is_charged_too() {
    let mut failed = AssistantMessage::start("scripted", "m");
    failed.stop_reason = StopReason::Error;
    failed.error_message = Some("overloaded".into());
    failed.usage = cost(0.5);
    let provider = ScriptedProvider::new([failed]);
    let ledger = ledger(0.0);
    let opts = Opts {
        ledger: Some(ledger.clone()),
        ..Opts::default()
    };
    let (agent, _) = agent_with(&provider, opts);

    let err = ask(&agent.view(), "anything?").await.unwrap_err();
    assert!(matches!(err, SideQuestionError::Failed { .. }), "{err:?}");
    assert_eq!(err.usage(), cost(0.5));
    assert_eq!(ledger.usd(), 0.5);
}

/// A conversation that has spent its budget asks the model nothing more,
/// a side question included: refused before any call, the cap named.
#[tokio::test]
async fn a_conversation_over_its_budget_asks_no_side_question() {
    let provider = ScriptedProvider::new([text_answer("never")]);
    let ledger = ledger(1.0);
    ledger.charge(&cost(1.0));
    let opts = Opts {
        history: vec![Message::user("hi")],
        ledger: Some(ledger.clone()),
        ..Opts::default()
    };
    let (agent, _) = agent_with(&provider, opts);

    let err = ask(&agent.view(), "why did it stop?").await.unwrap_err();
    assert!(
        matches!(err, SideQuestionError::OverBudget { .. }),
        "{err:?}"
    );
    assert_eq!(err.usage(), Usage::default());
    assert!(provider.requests().is_empty(), "no model call");
    assert_eq!(ledger.usd(), 1.0);

    // The human raises the cap: it is asked again.
    ledger.set_cap(crate::caps::ConversationCap::Usd(5.0));
    let provider = ScriptedProvider::new([text_answer("It hit the cap.")]);
    let opts = Opts {
        history: vec![Message::user("hi")],
        ledger: Some(ledger.clone()),
        ..Opts::default()
    };
    let (agent, _) = agent_with(&provider, opts);
    ask(&agent.view(), "why did it stop?").await.unwrap();
    let sent = &provider.requests()[0].messages;
    assert!(user_text(sent.last().unwrap()).contains("why did it stop?"));
}
