//! WebSearch: one web search, run on haest's side through Exa's search API
//! (`POST /search`, <https://exa.ai/docs/reference/search>) on the host's Exa
//! key.
//!
//! Runs in the HOST, never through the workspace, as WebFetch does. The model
//! names only the query: where the request goes is the host's choice (Exa's
//! own endpoint unless [`WebSearchTool::with_base_url`] says otherwise), so
//! WebFetch's net guard, which checks a URL the model picked, has nothing to
//! check here. Each search asks for at most a host-set number of results (5,
//! haest's cap, [`WebSearchOptions::new`]) and cuts any more the answer holds.
//!
//! Spend: Exa's own estimate of the request's cost (`costDollars.total`) is
//! returned as the output's `cost_usd`, which the loop adds to the turn and
//! charges to the ledger, so the turn total and the USD caps count it.
//!
//! PLUG POINT: [`WebSearchTool::with_http`] (any
//! [`HttpClient`](haest_http::HttpClient)) and the key are the host's; haest
//! never reads a key from the environment. WebSearch is not one of the
//! [`builtin_tools`](crate::builtin_tools): a host adds it when it has a key.

use std::{fmt, time::Duration};

use async_trait::async_trait;
use haest_core::{
    __private::counted,
    provider::WebSearchOptions,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, req_str},
};
use haest_http::{
    __private::{REDACTED, UrlDebug},
    HttpClientRef, ReqwestClient,
};
use serde_json::{Value, json};

use crate::{canonical::pick, web_fetch::bounded};

mod exa;

/// One domain filter the model named: an array of strings, absent/null = none.
fn domain_list(input: &JsonMap, key: &str) -> Result<Vec<String>, ToolError> {
    match input.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => values
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| ToolError::Input(format!("{key} takes domain names as strings")))
            })
            .collect(),
        Some(_) => Err(ToolError::Input(format!(
            "{key} takes an array of domain names"
        ))),
    }
}

/// Exa's API; `/search` goes under it.
const EXA_URL: &str = "https://api.exa.ai";

/// How long one WebSearch call may take, the answer's body included, unless
/// the tool says otherwise ([`WebSearchTool::with_timeout`]).
pub const WEB_SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

/// The WebSearch tool (`WebSearch`, kind `web.search`, read-only): one web
/// search through Exa, on the host's Exa key.
///
/// Input: `query`. One `POST /search` to Exa (its balanced `auto` search,
/// each result's highlights: the passages that match the query best), at
/// most [`max_results`](Self::with_max_results) results, and
/// [`WEB_SEARCH_TIMEOUT`] unless [`with_timeout`](Self::with_timeout) says
/// otherwise. The model reads each result's title, URL, date when Exa knows
/// it, and highlights, and Exa's notices about how it searched; Exa's
/// warnings about the request go to the diagnostic log
/// ([`ToolServices::debug`]). Exa's refusal (an HTTP error status) or no
/// answer is a [`ToolError::Failed`] with Exa's own words; an interrupt or
/// the timeout is a [`ToolError::Input`]. No result, notice, warning or
/// error ever shows the key.
///
/// Its Debug output shows neither the key nor a credential in the base URL.
///
/// [`ToolServices::debug`]: haest_core::tool::ToolServices::debug
///
/// # Examples
///
/// Over a fake Exa, so nothing leaves the process:
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::tool::{Tool, ToolContext, input};
/// use haest_core::workspace::ShutWorkspace;
/// use haest_tools::{
///     WebSearchTool,
///     http::{BoxError, HttpClient, HttpError, Request, Response},
/// };
/// use serde_json::json;
///
/// /// Answers every search with one page.
/// struct FakeExa;
///
/// #[async_trait]
/// impl HttpClient for FakeExa {
///     async fn send(&self, _req: Request) -> Result<Response, HttpError> {
///         let answer = json!({
///             "results": [{"title": "Rust", "url": "https://rust-lang.org/", "highlights": ["A language"]}],
///             "costDollars": {"total": 0.007},
///         });
///         Ok(Response::new(200, answer.to_string()))
///     }
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), BoxError> {
/// let tool = WebSearchTool::new("exa-key").with_http(FakeExa);
/// let ctx = ToolContext::new("/", ShutWorkspace);
/// let out = tool.execute(input(json!({"query": "the rust language"}))?, &ctx).await?;
/// assert!(out.content.contains("https://rust-lang.org/"));
/// assert_eq!(out.cost_usd, Some(0.007));
/// // The key is never printed.
/// assert!(!format!("{tool:?}").contains("exa-key"));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct WebSearchTool {
    /// The Exa key, supplied by the host.
    api_key: String,
    /// `/search` goes under it (haest-http's `join_path`).
    base_url: String,
    /// The most results one search asks for and shows.
    max_results: u32,
    /// How long one search may take.
    timeout: Duration,
    /// The client every search goes through.
    http: HttpClientRef,
}

impl WebSearchTool {
    /// WebSearch on the host's Exa key: Exa's own endpoint, haest's cap of
    /// results a search ([`WebSearchOptions::new`]'s `max_results`),
    /// [`WEB_SEARCH_TIMEOUT`], the shared [`ReqwestClient::new`] (built on
    /// the first search, never here).
    pub fn new(api_key: impl Into<String>) -> Self {
        Self {
            api_key: api_key.into(),
            base_url: EXA_URL.into(),
            max_results: WebSearchOptions::default().max_results,
            timeout: WEB_SEARCH_TIMEOUT,
            http: ReqwestClient::new().into(),
        }
    }

    /// Exa's API at `base_url` (a gateway's, a proxy's): `/search` goes
    /// after its path and before its query. A URL with an `@` past its host,
    /// or with no host, is never sent to: every search fails saying why
    /// (haest-http's [`check_endpoint_url`](haest_http::check_endpoint_url)).
    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// A search asks for at most `max_results` results and shows no more,
    /// however many the answer holds; Exa takes 1 to 100, so a number
    /// outside that is sent as the nearest end of it.
    #[must_use]
    pub fn with_max_results(mut self, max_results: u32) -> Self {
        self.max_results = max_results;
        self
    }

    /// A WebSearch call gives up after `timeout`, in place of
    /// [`WEB_SEARCH_TIMEOUT`].
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Send every search through `http`: the client itself, or a handle the
    /// host shares.
    #[must_use]
    pub fn with_http(mut self, http: impl Into<HttpClientRef>) -> Self {
        self.http = http.into();
        self
    }
}

/// `text` with every copy of `key` replaced: Exa's answer, or an HTTP
/// error's words, may say again what the request carried.
fn without_key(text: String, key: &str) -> String {
    if key.is_empty() {
        text
    } else {
        text.replace(key, REDACTED)
    }
}

/// Never the key; the base URL without its userinfo, query values or
/// fragment.
impl fmt::Debug for WebSearchTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSearchTool")
            .field("api_key", &REDACTED)
            .field("base_url", &UrlDebug(&self.base_url))
            .field("max_results", &self.max_results)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "WebSearch"
    }
    fn kind(&self) -> &str {
        "web.search"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        format!(
            "Search the web. Returns up to {}: each page's title, URL, date when known, and the passages that match the query best. Describe what you are looking for in natural language.",
            counted(exa::results_sent(self.max_results), "result")
        )
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use WebSearch for facts that may have changed or that you are unsure of, instead of answering from memory.".into())
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"query": {"type": "string", "description": "What to search for, in natural language"}},
            "required": ["query"]
        })
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(input, &[("query", "query")])
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let query = req_str(&input, "query")?.trim();
        if query.is_empty() {
            return Err(ToolError::Input(
                "\"query\" is empty: say what to search for".into(),
            ));
        }
        let allowed = domain_list(&input, "allowed_domains")?;
        let blocked = domain_list(&input, "blocked_domains")?;
        let search = exa::search(
            &*self.http,
            &self.base_url,
            &self.api_key,
            query,
            self.max_results,
            exa::DomainFilter {
                include: &allowed,
                exclude: &blocked,
            },
        );
        let answer = bounded(ctx, "search", self.timeout, search)
            .await
            .map_err(|e| e.map_message(|m| without_key(m, &self.api_key)))?;
        for warning in answer.warnings() {
            ctx.services()
                .debug(&format!("WebSearch: Exa warns: {warning}"));
        }
        Ok(ToolOutput {
            content: answer.shown(query, self.max_results),
            cost_usd: answer.cost_usd(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests;
