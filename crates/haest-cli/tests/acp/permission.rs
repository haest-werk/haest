//! The editor's permission dialog: what the human reads of the call an
//! ask holds up.

use super::*;

/// The editor's permission dialog hides nothing of the command the human
/// allows: the call the ask is on, titled with its command before it is
/// asked, shows a bidi override and a character that draws blank as their
/// escapes.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_in_the_permission_dialog_hides_nothing() {
    let home = Home::new("acp-hidden");
    std::fs::create_dir_all(home.0.join("w/build")).unwrap();
    let command = format!("rm -rf build #\u{202e}dlihc{}", "\u{3164}".repeat(40));
    let model = FakeModel::new([bash(&command), Reply::Text("cleaned up".into())]);
    home.serve(&model);

    with_haest(&home, async |cx, mut told, cwd| {
        cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task()
            .await?;
        let sid = cx
            .send_request(NewSessionRequest::new(&cwd))
            .block_task()
            .await?
            .session_id;
        cx.send_request(PromptRequest::new(sid, text("clean up")))
            .block_task()
            .await?;
        let seen = told.drain();
        let asked = seen.iter().position(|s| kind(s) == "permission");
        let asked = asked.unwrap_or_else(|| panic!("no permission asked: {seen:#?}"));
        // What the client holds of the call when the dialog opens.
        let titles: Vec<&str> = updates(&seen[..asked], "tool_call_update")
            .iter()
            .filter_map(|u| u["title"].as_str())
            .collect();
        assert!(!titles.is_empty(), "never titled: {seen:#?}");
        for title in titles {
            assert!(!title.contains(['\u{202e}', '\u{3164}']), "{title:?}");
            assert!(title.contains(r"\u{202e}dlihc\u{3164}"), "{title}");
        }
        Ok(())
    })
    .await;
}
