//! One call to Exa's search API and what the model reads of its answer.
//! The request and answer shapes are Exa's OpenAPI spec's
//! (<https://exa.ai/docs/reference/search>); its error envelope
//! (`requestId`, `error`, `tag`) is <https://exa.ai/docs/reference/error-codes>.

use std::{fmt::Write as _, ops::RangeInclusive};

use haest_core::{
    __private::{counted, real_cost},
    error::report,
    tool::ToolError,
};
use haest_http::{__private::join_path, HttpClient, Request, check_endpoint_url};
use serde::Deserialize;
use serde_json::json;

use super::without_key;
use crate::web_fetch::capped_body;

/// How many results Exa's search takes in one request.
const EXA_RESULTS: RangeInclusive<u32> = 1..=100;

/// How much of an error body that is not Exa's envelope (a gateway's page)
/// the model reads.
const REASON_CHARS: usize = 300;

/// `max_results` as Exa takes it: 1 to 100.
pub(super) fn results_sent(max_results: u32) -> u32 {
    max_results.clamp(*EXA_RESULTS.start(), *EXA_RESULTS.end())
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

/// The domains one search includes or excludes. Empty lists ask Exa for no
/// filter, as Claude Code's `allowed_domains`/`blocked_domains` do when absent.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct DomainFilter<'a> {
    pub include: &'a [String],
    pub exclude: &'a [String],
}

/// Send one search for `query` (`POST` to `search` under `base_url`, the key
/// in `x-api-key`) and read Exa's answer. Every copy of the key comes out of
/// the answer's text before anything reads it: a refusal, a result, a notice
/// and a warning never say it, and a refusal cut short never leaves a piece
/// of it at the edge.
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
    domains: DomainFilter<'_>,
) -> Result<Answer, ToolError> {
    check_endpoint_url(base_url).map_err(|e| ToolError::Failed(report(&e)))?;
    let mut body = json!({
        "query": query,
        "type": "auto",
        "numResults": results_sent(max_results),
        "contents": {"highlights": true},
    });
    if !domains.include.is_empty() {
        body["includeDomains"] = json!(domains.include);
    }
    if !domains.exclude.is_empty() {
        body["excludeDomains"] = json!(domains.exclude);
    }
    let req = Request::post(join_path(base_url, "search"))
        .with_header("x-api-key", api_key)
        .with_json(&body);
    let res = http
        .send(req)
        .await
        .map_err(|e| ToolError::Failed(format!("no answer from Exa: {}", report(&e))))?;
    let (status, ok) = (res.status, res.is_success());
    let body = capped_body(res).await?;
    // `<redacted>` holds no quote or backslash, so JSON stays JSON.
    let answer = without_key(String::from_utf8_lossy(&body).into_owned(), api_key);
    if !ok {
        return Err(refusal(status, &answer));
    }
    serde_json::from_str(&answer)
        .map_err(|e| ToolError::Failed(format!("Exa's answer is not a search result: {e}")))
}

/// Exa's refusal: its status, its tag, and its words (or the start of a
/// body that is not its envelope).
fn refusal(status: u16, body: &str) -> ToolError {
    let envelope: Refusal = serde_json::from_str(body).unwrap_or_default();
    let reason = envelope.error.unwrap_or_else(|| {
        let text: String = body.chars().take(REASON_CHARS).collect();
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
            n => format!("{} for \"{query}\":", counted(n, "result")),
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
