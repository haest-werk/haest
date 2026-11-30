//! Read's result as data: the lines as in the file, where they sit, and
//! whether a cap cut them short.

use serde_json::{Value, json};

use super::{big_file, read};
use crate::testkit::TestWorkspace;

async fn data(ws: &std::sync::Arc<TestWorkspace>, call: Value) -> Value {
    read(ws, call).await.unwrap().structured.unwrap()
}

/// As data, the lines come as they are in the file, and say where they sit:
/// a program that got lines 2 to 3 of 4 can tell.
#[tokio::test]
async fn as_data_the_text_has_no_numbers_and_says_which_part_of_the_file_it_is() {
    let ws = TestWorkspace::from_files([("/p/f.txt", "a\tx\nb\nc\nd\n")]);
    let part = data(&ws, json!({"file_path": "f.txt", "offset": 2, "limit": 2})).await;
    assert_eq!(part["text"], "b\nc");
    assert_eq!(
        (&part["startLine"], &part["endLine"], &part["totalLines"]),
        (&json!(2), &json!(3), &json!(4))
    );
    let whole = data(&ws, json!({"file_path": "f.txt"})).await;
    assert_eq!(whole["text"], "a\tx\nb\nc\nd");
    let past = data(&ws, json!({"file_path": "f.txt", "offset": 9})).await;
    assert_eq!(past["text"], "");
}

/// `truncated` is a cap's doing. The part a caller asked for is whole:
/// where it sits already says it is a part.
#[tokio::test]
async fn a_part_the_caller_asked_for_is_not_truncated() {
    let ws = TestWorkspace::from_files([("/p/f.txt", "a\nb\nc\nd\n")]);
    for call in [
        json!({"file_path": "f.txt"}),
        json!({"file_path": "f.txt", "limit": 1}),
        json!({"file_path": "f.txt", "offset": 2, "limit": 2}),
        json!({"file_path": "f.txt", "offset": 3}),
        json!({"file_path": "f.txt", "offset": 4, "limit": 50}),
        json!({"file_path": "f.txt", "offset": 9}),
    ] {
        let got = data(&ws, call.clone()).await;
        assert_eq!(got["truncated"], false, "{call}");
    }
}

#[tokio::test]
async fn a_read_a_cap_cut_short_is_truncated() {
    let ws = big_file();
    // The model's 2,000 lines, with no limit asked.
    let default = data(&ws, json!({"file_path": "big.txt"})).await;
    assert_eq!(default["totalLines"], 3000);
    assert!(default["endLine"].as_u64().unwrap() < 3000);
    assert_eq!(default["truncated"], true);
    // Its token budget, under a limit that asks for more than fits.
    let asked = data(&ws, json!({"file_path": "big.txt", "limit": 2500})).await;
    assert!(asked["endLine"].as_u64().unwrap() < 2500);
    assert_eq!(asked["truncated"], true);
}
