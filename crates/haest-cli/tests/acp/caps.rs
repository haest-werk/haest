//! A cap an editor's session reaches: the human is told the way past it, as
//! the terminal tells it (the `haest` command's remedy, slash commands
//! included: a client offers haest's own).

use super::*;

/// A request bigger than the request cap is not sent, and the prompt's
/// error says what failed and how to get past it.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_too_big_answers_with_the_way_past_the_cap() {
    let home = Home::new("acp-request-cap");
    let model = FakeModel::new([Reply::Text("never".into())]);
    home.serve(&model);

    with_haest(
        &home,
        &["--max-request-tokens", "10"],
        async |cx, _told, cwd| {
            cx.send_request(v1()).block_task().await?;
            let sid = cx
                .send_request(NewSessionRequest::new(&cwd))
                .block_task()
                .await?
                .session_id;
            let prompt = PromptRequest::new(sid, text("a request longer than ten tokens"));
            let refused = cx.send_request(prompt).block_task().await;
            let why = refused.expect_err("the request was over its cap").message;
            assert!(why.contains("not sent"), "{why}");
            assert!(why.contains("/compact"), "no way past: {why}");
            assert!(
                why.contains("HAEST_MAX_REQUEST_TOKENS"),
                "no way past: {why}"
            );
            Ok(())
        },
    )
    .await;
    assert!(model.requests().is_empty(), "the request was sent");
}

/// A turn the step cap stopped tells the human why, the way past the cap,
/// and that a message goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_a_turn_cap_stopped_says_the_way_past_it() {
    let home = Home::new("acp-turn-cap");
    let model = FakeModel::new([bash("true"), Reply::Text("never".into())]);
    home.serve(&model);

    let flags = [BASH, &["--max-turn-steps", "1"]].concat();
    with_haest(&home, &flags, async |cx, mut told, cwd| {
        cx.send_request(v1()).block_task().await?;
        let sid = cx
            .send_request(NewSessionRequest::new(&cwd))
            .block_task()
            .await?
            .session_id;
        let done = cx
            .send_request(PromptRequest::new(sid, text("run true")))
            .block_task()
            .await?;
        assert_eq!(done.stop_reason, StopReason::MaxTurnRequests);
        let said = said(&told.drain());
        assert!(said.contains("Turn stopped"), "{said}");
        assert!(said.contains("HAEST_MAX_TURN_STEPS"), "no way past: {said}");
        assert!(said.contains("Post a message to continue"), "{said}");
        Ok(())
    })
    .await;
    assert_eq!(model.requests().len(), 1, "a call past the cap");
}
