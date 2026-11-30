//! `see()`: a program puts pictures in front of the model, each a gated Read
//! whose media rides on the Code result.

use std::sync::Mutex;

use haest_core::tool::JsonMap;
use serde::Deserialize;
use serde_json::json;

use super::{Bridge, MAX_SEEN, Tally, lock_tally};

/// A see()'s claim on its pictures; what is not used goes back when it ends,
/// however it ends (an error, or the run dropping the call).
struct Held<'a> {
    tally: &'a Mutex<Tally>,
    left: usize,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        lock_tally(self.tally).held -= self.left;
    }
}

#[derive(Deserialize, Default)]
struct SeeInput {
    text: Option<String>,
    #[serde(default)]
    images: Vec<SeeImage>,
}

#[derive(Deserialize)]
struct SeeImage {
    path: Option<String>,
    label: Option<String>,
}

impl Bridge {
    /// Each image is a gated Read; its media rides on the Code result, up to MAX_SEEN a run.
    pub(super) async fn see(&self, args_json: &str) -> Result<String, String> {
        let input: SeeInput = serde_json::from_str(args_json).map_err(|e| format!("see(): {e}"))?;
        // Claimed before the first Read is awaited.
        let mut held = {
            let mut tally = self.tally();
            let already = tally.seen.len() + tally.held;
            if already + input.images.len() > MAX_SEEN {
                return Err(format!(
                    "see() shows at most {MAX_SEEN} pictures per run; {already} already attached or on the way."
                ));
            }
            tally.held += input.images.len();
            Held {
                tally: &self.tally,
                left: input.images.len(),
            }
        };
        for img in &input.images {
            let path = img
                .path
                .as_deref()
                .ok_or_else(|| "see(): every image needs a path".to_string())?;
            let mut read = JsonMap::new();
            read.insert("file_path".into(), json!(path));
            let out = self.invoke("Read", read).await?;
            if out.is_error {
                return Err(out.content);
            }
            if out.media.is_empty() {
                return Err(format!("see(): {path} is not an image or PDF"));
            }
            let mut tally = self.tally();
            tally.held -= 1;
            held.left -= 1;
            tally.seen.extend(out.media);
            let label = format!(
                "[picture {}: {}]",
                tally.seen.len(),
                img.label.as_deref().unwrap_or(path)
            );
            tally.notes.push(label);
        }
        if let Some(text) = input.text.filter(|t| !t.is_empty()) {
            self.tally().notes.push(text);
        }
        Ok(format!(
            "{} picture(s) attached to this result",
            input.images.len()
        ))
    }
}
