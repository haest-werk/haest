//! OpenAI Responses API adapter (raw SSE event stream). Request shaping lives
//! in `convert`; `stream` folds the events.
//!
//! [`ResponsesProvider`] is the provider, configured by [`ResponsesOptions`];
//! [`ProviderRegistry`](crate::ProviderRegistry) builds it for an `openai:`
//! spec and for a providers.json entry of `"type": "openai-responses"`. The request body comes from [`build_responses_body`] and the pure
//! functions it calls.

pub(crate) mod convert;
mod stream;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cache;
#[cfg(test)]
mod tests_convert;
#[cfg(test)]
mod tests_phase;
#[cfg(test)]
mod tests_thinking;

use haest_core::{
    cache::PrewarmRefused,
    provider::{ProviderRequest, ProviderStream},
    remedy::Remedies,
};

use convert::{asks_for_summary, build_responses_body};

use haest_http::Request;

use crate::{
    driver::{drive, not_sent},
    send::{
        OPENAI_URL, Sender, endpoint, endpoint_options, is_openai_api, json_post, sender_provider,
        with_session_header,
    },
};

endpoint_options! {
    /// Where a [`ResponsesProvider`] sends its requests, and with which key
    /// (sent as `Authorization: Bearer <api_key>`).
    ///
    /// [`ResponsesOptions::new`] takes the two every provider needs; set the
    /// others with the `with_*` setters. Its Debug output shows neither the key,
    /// nor a header's value, nor a `user:password@` in the base URL.
    ///
    /// ```
    /// use haest_providers::ResponsesOptions;
    ///
    /// let opts = ResponsesOptions::new("openai", "sk-...").with_header("OpenAI-Project", "proj_1");
    /// assert_eq!(opts.id(), "openai");
    /// assert_eq!(opts.base_url(), None);
    /// ```
    ResponsesOptions {
        api: "OpenAI's own API",
        url: "https://api.openai.com/v1",
        path: "responses",
        key: "authorization",
        auth: crate::send::AuthScheme::Bearer,
    }
}

/// OpenAI's Responses API as a [`Provider`](haest_core::Provider): the
/// built-in `openai` provider, and a providers.json entry of
/// `"type": "openai-responses"`.
///
/// An assistant message item's `phase` (a progress note, `commentary`, or
/// the answer, `final_answer`) is kept on its text part
/// ([`TextPhase`](haest_core::TextPhase)) and sent back with it in
/// history. A text with none goes back with one from its place: commentary
/// before its answer's first call, the final answer in an answer that calls
/// nothing. A commentary after a call of the same answer goes without its
/// phase to a Muse model (the provider `meta`, or a model id with a segment
/// starting `muse-`), which refuses one.
///
/// It runs stateless (`store: false`): each request carries the whole
/// history, and the model's reasoning survives between turns only as its
/// encrypted content, kept in the thinking part's `signature` and replayed to
/// the same provider. haest's effort maps onto OpenAI's levels (`off` is
/// `none`, `max` is `xhigh`); no effort sends no `reasoning` field. Only a
/// request whose [`thinking_display`](haest_core::ProviderRequest::thinking_display)
/// asks for the thinking text gets an automatic reasoning summary
/// (`summary: "auto"`, above `off`): OpenAI gives one only to an organization
/// it has verified, and refuses the call otherwise; after that refusal comes
/// the host's way to stop asking ([`with_remedies`](Self::with_remedies)).
/// A refusal or a `content_filter` stop ends the message
/// with [`StopReason::Refusal`](haest_core::StopReason::Refusal), running out of
/// output tokens with `MaxTokens`.
///
/// OpenAI caches the prompt by itself, for its own time: the breakpoints of
/// a request's [`cache`](haest_core::ProviderRequest::cache) plan are not
/// sent. Its [`routing_key`](haest_core::ProviderRequest::routing_key) is
/// dropped: the API's one key, `prompt_cache_key`, partitions the cache on
/// GPT-5.6 and later, so a key per conversation would keep conversations
/// from sharing it. That key is the plan's
/// [`partition_key`](haest_core::cache::CachePlan::partition_key), sent when
/// the base URL is OpenAI's own API, and not to any other server. The
/// Responses API reports no cost: an answer is priced from
/// [`ResponsesOptions::with_pricing`] (the registry sets the catalog's). It
/// sends no cache pre-warm ([`check_prewarm`](Self::check_prewarm)).
///
/// ```
/// use haest_core::Provider;
/// use haest_providers::{ResponsesOptions, ResponsesProvider, http::HttpClientRef};
///
/// let opts = ResponsesOptions::new("openai", "sk-...");
/// let provider = ResponsesProvider::new(opts, HttpClientRef::default());
/// assert_eq!(provider.id(), "openai");
/// ```
///
/// Cloning is cheap: a clone shares the client.
#[derive(Debug, Clone)]
pub struct ResponsesProvider {
    opts: ResponsesOptions,
    sender: Sender,
    /// The host's words after OpenAI refuses a summary a request asked for
    /// ([`with_remedies`](Self::with_remedies)).
    remedies: Remedies,
}

sender_provider!(ResponsesProvider, ResponsesOptions, remedies: Remedies::default();
    /// OpenAI's own API caches the prompt by itself, every model; another
    /// server's caching is not known.
    fn caches_by_itself(&self, _model: &str) -> bool {
        is_openai_api(self.opts.base_url())
    }
);

impl ResponsesProvider {
    /// The request body's output cap field ([`Sender`]).
    const MAX_TOKENS_FIELD: &str = "max_output_tokens";

    /// Sends `req` and streams the answer (the
    /// [`Provider`](haest_core::Provider) method, callable without importing
    /// the trait).
    pub fn stream(&self, req: ProviderRequest) -> ProviderStream {
        let price = self.opts.pricing.get(&req.model).cloned();
        let mut fold = stream::ResponsesFold::new(&self.opts.id, &req, price);
        if asks_for_summary(req.effort, req.thinking_display) {
            fold = fold.asking_for_summary(self.remedies.clone());
        }
        if let Some(Err(refused)) = req.prewarm.then(|| self.check_prewarm(&req)) {
            return not_sent(fold, &refused.to_string(), &req.cancel);
        }
        let sender = self.sender.for_call(req.max_tokens);
        drive(sender, self.http_request(&req), req.cancel, fold)
    }

    /// The same provider adding the host's `remedies` (its setting, its
    /// command) after a refusal a setting caused:
    /// [`Limit::ThinkingSummary`](haest_core::remedy::Limit::ThinkingSummary),
    /// OpenAI refusing the reasoning summary that
    /// [`ThinkingDisplay::Summarized`](haest_core::ThinkingDisplay::Summarized)
    /// asks for, and only after a request that asked for one. Without it the
    /// refusal is OpenAI's message alone.
    ///
    /// ```
    /// use haest_core::remedy::Limit;
    /// use haest_providers::{ResponsesOptions, ResponsesProvider, http::HttpClientRef};
    ///
    /// let provider = ResponsesProvider::new(ResponsesOptions::new("openai", "sk-..."), HttpClientRef::default())
    ///     .with_remedies(|limit: Limit| {
    ///         (limit == Limit::ThinkingSummary).then(|| "Turn thinking summaries off in your settings.".to_string())
    ///     });
    /// ```
    #[must_use]
    pub fn with_remedies(mut self, remedies: impl Into<Remedies>) -> Self {
        self.remedies = remedies.into();
        self
    }

    /// Whether [`stream`](Self::stream) sends `req` as a cache pre-warm:
    /// never yet. OpenAI documents `prompt_cache_options.prewarm` for
    /// GPT-5.6 and later, but not what such a response streams nor whether
    /// a hit restarts an entry's lifetime, and a model id does not say its
    /// generation. A pre-warm request ends with this refusal as its error,
    /// and nothing is sent.
    ///
    /// ```
    /// use haest_core::ProviderRequest;
    /// use haest_providers::{ResponsesOptions, ResponsesProvider, http::HttpClientRef};
    ///
    /// let provider = ResponsesProvider::new(ResponsesOptions::new("openai", "sk-..."), HttpClientRef::default());
    /// let warm = ProviderRequest::new("gpt-6.1-sol", vec![]).with_prewarm(true);
    /// assert!(provider.check_prewarm(&warm).is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// Always [`PrewarmRefused::Unsupported`].
    pub fn check_prewarm(&self, _req: &ProviderRequest) -> Result<(), PrewarmRefused> {
        Err(PrewarmRefused::Unsupported {
            provider: self.opts.id.clone(),
        })
    }

    /// Whether [`ThinkingDisplay::Summarized`](haest_core::ThinkingDisplay::Summarized)
    /// needs an effort to show `model`'s thinking: always, since the
    /// summary rides the `reasoning` field, which a request with no effort
    /// leaves out.
    pub fn summary_needs_effort(&self, _model: &str) -> bool {
        true
    }

    fn http_request(&self, req: &ProviderRequest) -> Request {
        let post = json_post(
            endpoint(self.opts.base_url(), OPENAI_URL, "responses"),
            self.opts.auth_scheme,
            &self.opts.api_key,
            &build_responses_body(&self.opts, req),
            &self.opts.headers,
        );
        with_session_header(
            post,
            self.opts.session_header.as_deref(),
            req.agent_routing_key().as_deref(),
        )
    }
}
