//! [`task_notifications`]: the `<task-notification>` blocks in a text, read
//! back, so a test checks what a notice says by its parts.

/// One `<task-notification>` block, read back: each element's text,
/// unescaped; None for an element it left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Notified {
    /// `<task-id>`.
    pub task_id: String,
    /// `<status>`: `completed`, `failed` or `killed`.
    pub status: Option<String>,
    /// `<summary>`.
    pub summary: String,
    /// `<note>`.
    pub note: Option<String>,
    /// `<result>`.
    pub result: Option<String>,
    /// `<event>`.
    pub event: Option<String>,
    /// The elements' names, in the order the block has them.
    pub order: Vec<String>,
}

/// Every `<task-notification>` block in `text`, in order.
///
/// # Panics
///
/// When a block is not one element per line, each closed on its own line,
/// or holds an element the shape does not have: what a test should fail on.
///
/// ```
/// use haest_core::{__private::{TaskNotification, TaskStatus}, testing::task_notifications};
///
/// let block = TaskNotification::new("b1", "Background command \"make\" completed (exit code 0)")
///     .with_status(TaskStatus::Completed)
///     .with_result("a < b")
///     .render();
/// let [read] = task_notifications(&format!("before\n{block}\nafter")).try_into().unwrap();
/// assert_eq!((read.task_id.as_str(), read.status.as_deref()), ("b1", Some("completed")));
/// assert_eq!(read.result.as_deref(), Some("a < b"));
/// ```
#[must_use]
pub fn task_notifications(text: &str) -> Vec<Notified> {
    const OPEN: &str = "<task-notification>\n";
    const CLOSE: &str = "\n</task-notification>";
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(OPEN) {
        let body = &rest[at + OPEN.len()..];
        let end = body.find(CLOSE).expect("a block is closed");
        found.push(read(&body[..end]));
        rest = &body[end + CLOSE.len()..];
    }
    found
}

/// The elements of one block's inside.
fn read(mut body: &str) -> Notified {
    let mut n = Notified::default();
    while !body.is_empty() {
        let tag_end = body.find('>').expect("an element opens");
        let tag = body[..tag_end]
            .strip_prefix('<')
            .expect("an element opens at a line's start");
        let close = format!("</{tag}>");
        let inner = &body[tag_end + 1..];
        let stop = inner.find(&close).expect("an element is closed");
        let text = unescaped(&inner[..stop]);
        match tag {
            "task-id" => n.task_id = text,
            "status" => n.status = Some(text),
            "summary" => n.summary = text,
            "note" => n.note = Some(text),
            "result" => n.result = Some(text),
            "event" => n.event = Some(text),
            other => panic!("<{other}> is no element of a task notification"),
        }
        n.order.push(tag.to_string());
        body = &inner[stop + close.len()..];
        if !body.is_empty() {
            body = body
                .strip_prefix('\n')
                .expect("each element on a line of its own");
        }
    }
    n
}

fn unescaped(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
