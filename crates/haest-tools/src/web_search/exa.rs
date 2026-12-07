//! One call to Exa's search API and what the model reads of its answer.
//! The request and answer shapes are Exa's OpenAPI spec's
//! (<https://exa.ai/docs/reference/search>); its error envelope
//! (`requestId`, `error`, `tag`) is <https://exa.ai/docs/reference/error-codes>.

use std::fmt::Write as _;

use haest_core::{__private::real_cost, error::report, tool::ToolError};
use haest_http::{__private::join_path, HttpClient, Request, check_endpoint_url};
use serde::Deserialize;
use serde_json::json;

use crate::web_fetch::capped_body;

/// The most results Exa's search takes in one request, and the fewest.
const EXA_RESULTS: (u32, u32) = (1, 100);

/// How much of an error body that is not Exa's envelope (a gateway's page)
/// the model reads.
const REASON_CHARS: usize = 300;

/// `max_results` as Exa takes it: 1 to 100.
pub(super) fn results_sent(max_results: u32) -> u32 {
    max_results.clamp(EXA_RESULTS.0, EXA_RESULTS.1)
}

/// Exa's answer to a search: the parts haest reads.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Answer {
    results: Vec<Hit>,
    cost_dollars: Option<Cost>,
    /// How the results were made, written for the model.
    notices: Vec<Note>,
    /// About the request, written for whoever maintains it: never the model's.
    warnings: Vec<Note>,
}

/// One result.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Hit {
    title: Option<String>,
    url: String,
    published_date: Option<String>,
    author: Option<String>,
    highlights: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Cost {
    total: Option<f64>,
}

/// A notice or a warning: its `message` is complete on its own.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Note {
    message: String,
}

/// Exa's error envelope.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Refusal {
    error: Option<String>,
    tag: Option<String>,
}

/// Send one search for `query` (`POST` to `search` under `base_url`, the key
/// in `x-api-key`) and read Exa's answer.
///
/// # Errors
///
/// A [`ToolError::Failed`] when `base_url` cannot be sent to, no answer
/// came, Exa refused (its status, its tag and its own words), or the answer
/// is not Exa's; a [`ToolError::Input`] for a body past WebFetch's byte cap.
pub(super) async fn search(
    http: &dyn HttpClient,
    base_url: &str,
    api_key: &str,
    query: &str,
    max_results: u32,
) -> Result<Answer, ToolError> {
    check_endpoint_url(base_url).map_err(|e| ToolError::Failed(report(&e)))?;
    let body = json!({
        "query": query,
        "type": "auto",
        "numResults": results_sent(max_results),
        "contents": {"highlights": true},
    });
    let req = Request::post(join_path(base_url, "search"))
        .with_header("x-api-key", api_key)
        .with_json(&body);
    let res = http
        .send(req)
        .await
        .map_err(|e| ToolError::Failed(format!("no answer from Exa: {}", report(&e))))?;
    let (status, ok) = (res.status, res.is_success());
    let answer = capped_body(res).await?;
    if !ok {
        return Err(refusal(status, &answer));
    }
    serde_json::from_slice(&answer)
        .map_err(|e| ToolError::Failed(format!("Exa's answer is not a search result: {e}")))
}

/// Exa's refusal: its status, its tag, and its words (or the start of a
/// body that is not its envelope).
fn refusal(status: u16, body: &[u8]) -> ToolError {
    let envelope: Refusal = serde_json::from_slice(body).unwrap_or_default();
    let reason = envelope.error.unwrap_or_else(|| {
        let text: String = String::from_utf8_lossy(body)
            .chars()
            .take(REASON_CHARS)
            .collect();
        match text.trim() {
            "" => "no reason given".into(),
            text => text.into(),
        }
    });
    let tag = envelope.tag.map(|t| format!(" {t}")).unwrap_or_default();
    ToolError::Failed(format!(
        "Exa refused the search (HTTP {status}{tag}): {reason}"
    ))
}

/// `text` on one line, each run of whitespace one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Answer {
    /// What the model reads: each of the first `max_results` results with
    /// a URL (title, URL, date and author when known, highlights), then
    /// Exa's notices.
    pub(super) fn shown(&self, query: &str, max_results: u32) -> String {
        let hits: Vec<&Hit> = (self.results.iter())
            .filter(|h| !h.url.is_empty())
            .take(results_sent(max_results) as usize)
            .collect();
        let mut out = match hits.len() {
            0 => format!("No results for \"{query}\"."),
            n => format!("{n} results for \"{query}\":"),
        };
        for (n, hit) in hits.iter().enumerate() {
            let title = hit.title.as_deref().map(one_line);
            let title = title
                .as_deref()
                .filter(|t| !t.is_empty())
                .unwrap_or("(no title)");
            let _ = write!(out, "\n\n{}. {title}\n   {}", n + 1, hit.url);
            let date = (hit.published_date.as_deref()).map(|d| d.get(..10).unwrap_or(d));
            let byline: Vec<&str> = [date, hit.author.as_deref()]
                .into_iter()
                .flatten()
                .filter(|s| !s.trim().is_empty())
                .collect();
            if !byline.is_empty() {
                let _ = write!(out, "\n   {}", byline.join(", "));
            }
            for passage in &hit.highlights {
                let _ = write!(out, "\n   {}", one_line(passage));
            }
        }
        for note in &self.notices {
            let _ = write!(out, "\n\nNote from Exa: {}", one_line(&note.message));
        }
        out
    }

    /// What Exa says the search cost, when it said: a real amount only.
    pub(super) fn cost_usd(&self) -> Option<f64> {
        real_cost(self.cost_dollars.as_ref().and_then(|c| c.total))
    }

    /// Exa's warnings about the request, for the diagnostic log.
    pub(super) fn warnings(&self) -> impl Iterator<Item = &str> {
        self.warnings.iter().map(|w| w.message.as_str())
    }
}
