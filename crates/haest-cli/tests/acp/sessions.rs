//! A session as an editor drives it: opened, prompted, allowed, cancelled
//! and loaded again.

use super::*;

/// initialize, session/new, a prompt whose tool call asks first: the client
/// sees the call, allows it, sees it complete and the answer stream, and the
/// turn ends. Then the session closes, and a load tells its history again.
#[tokio::test(flavor = "multi_thread")]
async fn an_editor_opens_a_session_allows_a_call_and_loads_it_again() {
    let home = Home::new("acp-allow");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let model = FakeModel::new([bash("rm -rf build"), Reply::Text("cleaned up".into())]);
    home.serve(&model);
    let build = home.0.join("w/build");

    with_haest(&home, BASH, async |cx, mut told, cwd| {
        let init = cx
            .send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let init = serde_json::to_value(&init).unwrap();
        assert_eq!(init["agentInfo"]["name"], "haest", "{init}");
        assert_eq!(init["agentCapabilities"]["loadSession"], true, "{init}");

        let new = cx
            .send_request(NewSessionRequest::new(&cwd))
            .block_task()
            .await?;
        let modes = new.modes.as_ref().expect("haest's modes");
        assert_eq!(&*modes.current_mode_id.0, "default");
        let sid: SessionId = new.session_id.clone();
        let commands = told.until(|s| kind(s) == "available_commands_update").await;
        let names = &updates(&commands, "available_commands_update")[0]["availableCommands"];
        assert!(names.to_string().contains("\"compact\""), "{names}");

        let done = cx
            .send_request(PromptRequest::new(sid.clone(), text("clean up")))
            .block_task()
            .await?;
        assert_eq!(done.stop_reason, StopReason::EndTurn);
        let seen = told.drain();
        // Announced as the model starts it, before its input is in; its
        // input, as it runs, says what it does.
        let call = &updates(&seen, "tool_call")[0];
        assert_eq!(call["toolCallId"], "call-1", "{seen:#?}");
        assert_eq!(call["kind"], "execute");
        // Pending is the protocol's default, left off the wire.
        assert_eq!(call["status"].as_str().unwrap_or("pending"), "pending");
        let ended = updates(&seen, "tool_call_update");
        let running = ended.iter().find(|u| u["status"] == "in_progress");
        let running = running.unwrap_or_else(|| panic!("never in progress: {seen:#?}"));
        assert_eq!(running["title"], "rm -rf build");
        let ask = seen.iter().find_map(|s| match s {
            Seen::Asked(a) => Some(a),
            Seen::Update(..) => None,
        });
        let ask = ask.unwrap_or_else(|| panic!("no permission asked: {seen:#?}"));
        assert_eq!(
            ask["toolCall"]["toolCallId"], "call-1",
            "the ask is on the call"
        );
        let completed = ended.iter().find(|u| u["status"] == "completed");
        assert!(completed.is_some(), "{seen:#?}");
        assert_eq!(said(&seen), "cleaned up");
        assert!(!build.exists(), "the allowed call ran");

        // Closed, then loaded: its history told again before the answer.
        cx.send_request(CloseSessionRequest::new(sid.clone()))
            .block_task()
            .await?;
        cx.send_request(LoadSessionRequest::new(sid, &cwd))
            .block_task()
            .await?;
        let history = told.until(|s| kind(s) == "available_commands_update").await;
        let first = &updates(&history, "user_message_chunk")[0];
        assert_eq!(first["content"]["text"], "clean up", "{history:#?}");
        assert_eq!(updates(&history, "tool_call")[0]["toolCallId"], "call-1");
        assert_eq!(said(&history), "cleaned up");
        Ok(())
    })
    .await;
}

/// No ACP client draws an ANVIL block: an editor's session teaches the
/// model none, even with `anvil` set in the user's own file.
#[tokio::test(flavor = "multi_thread")]
async fn an_editors_session_teaches_no_anvil_block() {
    let home = Home::new("acp-anvil");
    let model = FakeModel::new([Reply::Text("ok".into())]);
    home.serve(&model);
    let config = home.0.join(".config/haest/config.toml");
    std::fs::write(config, "anvil = [\"choice\"]").unwrap();

    with_haest(&home, BASH, async |cx, _told, cwd| {
        cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let sid = cx
            .send_request(NewSessionRequest::new(&cwd))
            .block_task()
            .await?
            .session_id;
        let done = cx
            .send_request(PromptRequest::new(sid, text("deploy")))
            .block_task()
            .await?;
        assert_eq!(done.stop_reason, StopReason::EndTurn);
        Ok(())
    })
    .await;
    let sent = model.requests();
    assert_eq!(sent.len(), 1);
    assert!(!teaches_anvil(&sent[0]));
}

/// A cancel mid-turn: the running call is stopped, and the prompt answers
/// cancelled.
#[tokio::test(flavor = "multi_thread")]
async fn an_editor_cancels_a_turn_and_its_prompt_answers_cancelled() {
    let home = Home::new("acp-cancel");
    let model = FakeModel::new([bash("sleep 30"), Reply::Text("never".into())]);
    home.serve(&model);

    with_haest(&home, BASH, async |cx, mut told, cwd| {
        cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let sid = cx
            .send_request(NewSessionRequest::new(&cwd))
            .block_task()
            .await?
            .session_id;
        let prompt = cx
            .send_request(PromptRequest::new(sid.clone(), text("wait a while")))
            .block_task();
        let cancel = async {
            let running = |s: &Seen| kind(s) == "tool_call_update";
            told.until(running).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            cx.send_notification(CancelNotification::new(sid.clone()))
        };
        let (done, cancelled) = tokio::join!(prompt, cancel);
        cancelled?;
        assert_eq!(done?.stop_reason, StopReason::Cancelled);
        assert_eq!(model.requests().len(), 1, "no model call after the cancel");
        Ok(())
    })
    .await;
}
