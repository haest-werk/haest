//! Which web search a conversation carries: OpenRouter's server tool on
//! every model call, or WebSearch run on haest's side through Exa.

use haest_core::{
    __private::read_key, KeySource, provider::WebSearchEngine, provider::WebSearchOptions,
};
use haest_providers::http::HttpClientRef;
use haest_settings::Settings;
use haest_tools::WebSearchTool;

/// The name the host is asked for the Exa key: the one Exa's own SDKs read.
const EXA_KEY: &str = "EXA_API_KEY";

/// The web search a conversation carries.
#[derive(Debug)]
pub(crate) enum Search {
    /// `web_search` is off.
    Off,
    /// OpenRouter's server tool on every model call
    /// ([`SharedDeps::with_web_search`](haest_core::SharedDeps::with_web_search)).
    Server(WebSearchOptions),
    /// WebSearch, run on haest's side: no server tool is sent.
    Exa(WebSearchTool),
}

impl Search {
    /// The server tool's options, or WebSearch sending through `http`: at
    /// most one of the two.
    pub(crate) fn split(
        self,
        http: HttpClientRef,
    ) -> (Option<WebSearchOptions>, Option<WebSearchTool>) {
        match self {
            Search::Off => (None, None),
            Search::Server(opts) => (Some(opts), None),
            Search::Exa(tool) => (None, Some(tool.with_http(http))),
        }
    }
}

/// `web_search = "exa"`, but the Exa key the host set could not be read: its
/// reason. OpenRouter's Exa, billed to another account, never stands in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("web_search is exa, but no web search: {0}")]
pub(crate) struct NoSearch(String);

/// The web search `s.web_search` asks for: with `exa` and an Exa key the host
/// answers (`EXA_API_KEY`), WebSearch on haest's side, with haest's cap of
/// results a search and `timeouts.web_search`; with `exa` and no key, or any
/// other engine, OpenRouter's server tool, as before. No other engine asks
/// for the key.
///
/// # Errors
///
/// [`NoSearch`] with `exa` and a key the host set but could not read.
/// [`build`](fn@crate::build) warns and goes on with no web search.
pub(crate) fn web_search(s: &Settings, keys: &dyn KeySource) -> Result<Search, NoSearch> {
    let Some(opts) = s.web_search_options() else {
        return Ok(Search::Off);
    };
    if opts.engine != WebSearchEngine::Exa {
        return Ok(Search::Server(opts));
    }
    Ok(match read_key(keys, EXA_KEY).map_err(NoSearch)? {
        Some(key) => Search::Exa(WebSearchTool::new(key).with_timeout(s.timeouts.web_search)),
        None => Search::Server(opts),
    })
}
