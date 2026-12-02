//! What a status says about the context: nothing before a model call, then
//! what the last call filled, against the window it is measured by.

use haest_core::{
    Tools, Usage,
    testing::{ScriptedProvider, text_answer},
};

use super::{hub, support::*};
use crate::{Input, start};

#[tokio::test]
async fn the_status_carries_the_context_the_last_model_call_filled() {
    let mut answer = text_answer("hi");
    answer.usage = Usage {
        input: 1_000,
        cache_read: 30_000,
        output: 500,
        ..Usage::default()
    };
    let model = ScriptedProvider::new([answer]);
    let session = start(agent(&model, Tools::new()), hub());

    assert_eq!(
        session.snapshot().await.unwrap().context,
        None,
        "no call yet"
    );
    let end = session.turn(Input::human("go")).await.unwrap();
    assert_eq!(end.error, None);
    let now = session.snapshot().await.unwrap();
    assert_eq!(now.context, Some(31_500), "what the call read and wrote");
    assert_eq!(
        now.compact_at, None,
        "a bare agent compacts only when asked"
    );
    session.close().await;
}
