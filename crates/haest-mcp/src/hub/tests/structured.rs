//! A tool whose server declares an `outputSchema`: haest offers the schema,
//! and every result's `structuredContent` (an error's too) as data.

use super::*;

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
