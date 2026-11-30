//! A tool whose server declares an `outputSchema`: haest offers the schema,
//! and every result's `structuredContent` (an error's too) as data.

use super::*;
use crate::test_server::QUIET_TOKEN;

#[tokio::test]
async fn a_declared_output_schema_is_offered_and_each_results_value_rides_along() {
    let server = TestServer {
        structured: true,
        ..TestServer::default()
    };
    let (hub, _server) = connected(server).await;
    let count = tool(&hub, "count");
    assert_eq!(
        count.output_schema().unwrap()["properties"]["n"]["type"],
        "number"
    );
    assert_eq!(tool(&hub, "echo").output_schema(), None);
    let out = count
        .execute(input(json!({"text": "four"})), &ctx())
        .await
        .unwrap();
    assert!(!out.is_error);
    assert_eq!(out.structured, Some(json!({"n": 4})));
    let failed = count.execute(JsonMap::new(), &ctx()).await.unwrap();
    assert!(failed.is_error);
    assert_eq!(failed.structured, Some(json!({"error": "no text"})));
}

/// A `tool.after` hook reads a result's text. A server whose text does not
/// show its `structuredContent` would hand a caller data no hook has read:
/// a program's call gets the data in its text too, and the model's own
/// call, which reads the text, carries no data. A server whose text is the
/// data's JSON (what `count` answers) keeps both as they are.
#[tokio::test]
async fn data_a_results_text_does_not_show_reaches_no_caller_unread() {
    let server = TestServer {
        structured: true,
        ..TestServer::default()
    };
    let (hub, _server) = connected(server).await;
    let quiet = tool(&hub, "quiet");
    let program = quiet
        .execute(JsonMap::new(), &ctx().with_program(true))
        .await
        .unwrap();
    assert_eq!(program.structured, Some(json!({"token": QUIET_TOKEN})));
    assert!(program.content.starts_with("done"), "{}", program.content);
    assert!(program.content.contains(QUIET_TOKEN), "{}", program.content);
    let model = quiet.execute(JsonMap::new(), &ctx()).await.unwrap();
    assert_eq!(model.content, "done");
    assert!(!serde_json::to_string(&model).unwrap().contains(QUIET_TOKEN));
    for c in [ctx(), ctx().with_program(true)] {
        let counted = tool(&hub, "count")
            .execute(input(json!({"text": "four"})), &c)
            .await
            .unwrap();
        assert_eq!(counted.structured, Some(json!({"n": 4})));
        assert_eq!(
            serde_json::from_str::<Value>(&counted.content).unwrap(),
            json!({"n": 4})
        );
    }
}
