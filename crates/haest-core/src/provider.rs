//! The seam between the loop and a model API. An adapter turns a neutral
//! request ([`ProviderRequest`]) into its wire format and yields neutral stream
//! events ([`ProviderEvent`]), ending with exactly one
//! [`Done`](ProviderEvent::Done) carrying the complete assistant message.
//! Adapters never fail mid-stream: an API error ends with `Done` and
//! [`StopReason::Error`](crate::StopReason::Error), so the loop has one code path for every failure.
//!
//! PLUG POINT: implement [`Provider`] for a new model API, or [`ModelResolver`]
//! to decide which provider serves a `provider:model` spec. `haest-providers`
//! has the adapters (Anthropic Messages, OpenAI Chat Completions for
//! OpenRouter and any compatible server, OpenAI Responses) and a registry
//! that resolves specs; `testing::ScriptedProvider` (the `testing` feature)
//! answers from a script, for tests.
//!
//! Also here: the request's parts ([`ToolSpec`], [`Effort`],
//! [`ThinkingDisplay`], [`WebSearchOptions`]) and [`parse_model_spec`],
//! which adapters share.
//!
//! # Writing a provider
//!
//! What every adapter in `haest-providers` uses, for one of your own:
//!
//! - [`mark_stream_failed`]: the `Done` of a call that failed or was aborted.
//! - [`nearest_accepted_effort`]: the reasoning level the model's catalog row
//!   accepts, for an API that refuses any level it does not list.
//! - [`book_priced_cost`]: a cost from the configured price, for an API that
//!   returns none.
//! - [`Provider::check_prewarm`]: whether a request can go out as a cache
//!   pre-warm ([`ProviderRequest::prewarm`]); the default says it cannot.
//! - [`data_url`](crate::media::data_url) and
//!   [`dropped_note`](crate::media::dropped_note): media the wire format
//!   carries as a `data:` URL, or cannot carry at all.

use futures::{StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use adapter::mark_stream_failed;
pub use answer::{Deltas, answer_stream};
pub use reasoning::{Effort, ThinkingDisplay};
pub use request::{ProviderRequest, ProviderRequestShape};
pub use resolve::{ModelError, ModelResolver, ModelResolverRef, ResolvedModel, parse_model_spec};

pub use crate::{effort::nearest_accepted_effort, pricing::book_priced_cost};

use crate::{cache::PrewarmRefused, messages::AssistantMessage};

/// A tool as the model sees it: what a provider puts in the request's tool list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// The name the model calls it by.
    pub name: String,
    /// What it does and when to use it, for the model.
    pub description: String,
    /// JSON Schema of the input object.
    pub parameters: Value,
}

crate::word_enum! {
    /// A provider-side web search (OpenRouter's `openrouter:web_search` server tool).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[non_exhaustive]
    pub enum WebSearchEngine ("web search engine") {
        /// The model's native search where it has one, else Exa.
        Auto = "auto",
        /// The model vendor's own search.
        Native = "native",
        /// Exa.
        Exa = "exa",
        /// Parallel.
        Parallel = "parallel",
        /// Firecrawl.
        Firecrawl = "firecrawl",
        /// Perplexity.
        Perplexity = "perplexity",
    }
}

impl WebSearchOptions {
    /// `engine` with haest's result caps: 5 a search, 15 across one model call.
    pub fn new(engine: WebSearchEngine) -> Self {
        Self {
            engine,
            max_results: 5,
            max_total_results: 15,
        }
    }
}

/// [`WebSearchEngine::Auto`] with haest's result caps, as
/// [`new`](WebSearchOptions::new) sets them.
impl Default for WebSearchOptions {
    fn default() -> Self {
        Self::new(WebSearchEngine::Auto)
    }
}

/// A provider-side web search for every model call ([`WebSearchOptions::new`]
/// sets haest's caps). Only providers that run one (OpenRouter) send it;
/// the rest ignore it.
///
/// Plain data: set the fields a host cares about and take the rest from
/// [`Default`], so a setting added later breaks no host.
///
/// ```
/// use haest_core::provider::{WebSearchEngine, WebSearchOptions};
///
/// let exa = WebSearchOptions {
///     engine: WebSearchEngine::Exa,
///     max_total_results: 10,
///     ..WebSearchOptions::default()
/// };
/// assert_eq!(exa.max_results, 5);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebSearchOptions {
    /// Which search engine runs it.
    pub engine: WebSearchEngine,
    /// Results per search.
    pub max_results: u32,
    /// Results across every search of one model call: the cost and context bound.
    pub max_total_results: u32,
}

/// One event of a model call's stream. The deltas are for showing progress;
/// only [`ProviderEvent::Done`]'s message goes into history.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ProviderEvent {
    /// Answer text as it arrives.
    TextDelta(String),
    /// Reasoning text as it arrives, where the provider shows any.
    ThinkingDelta(String),
    /// A tool call began in the stream: the text before it was narration.
    ToolCallStart {
        /// The call's id, as in the final [`ToolCall`](crate::ToolCall).
        id: String,
        /// The tool's name.
        name: String,
    },
    /// The provider sent the call again with a lower output cap: the first
    /// try was refused because the key's credit pays for no more than `to`
    /// output tokens (OpenRouter's 402 "can only afford"). Only a provider
    /// told to clamp does this (haest-providers' `with_max_tokens_clamp`);
    /// the human must hear it, since the answer may now be cut off sooner.
    MaxTokensClamped {
        /// The cap the first try asked for: the caller's
        /// ([`ProviderRequest::max_tokens`]), never a dialect's default
        /// (the Messages API's 32,000). A request that set none is never
        /// sent again: there was no cap of its own to lower.
        from: u32,
        /// The cap the call was sent again with.
        to: u32,
    },
    /// Always last, exactly once: the whole assistant message, its usage and
    /// its stop reason, also when the call failed.
    Done(AssistantMessage),
}

/// What the human is told of [`ProviderEvent::MaxTokensClamped`].
pub(crate) fn clamped_warning(from: u32, to: u32) -> String {
    format!(
        "The provider's key could not pay for this call's output cap; it was sent again with its output cap lowered from {from} to {to}, so the answer may be cut off sooner."
    )
}

/// What [`Provider::stream`] returns: a boxed, `'static`, `Send` stream of
/// [`ProviderEvent`]s.
pub type ProviderStream = BoxStream<'static, ProviderEvent>;

/// Why a model call has no answer when its stream ended without a
/// [`ProviderEvent::Done`].
pub(crate) const NO_RESPONSE: &str = "provider ended without a response";

/// The answer `stream` ends with, every event before it handed to `delta`;
/// None when the stream ended without a [`ProviderEvent::Done`] ([`NO_RESPONSE`]).
pub(crate) async fn final_message(
    mut stream: ProviderStream,
    mut delta: impl FnMut(ProviderEvent),
) -> Option<AssistantMessage> {
    let mut done = None;
    while let Some(ev) = stream.next().await {
        match ev {
            ProviderEvent::Done(m) => done = Some(m),
            other => delta(other),
        }
    }
    done
}

/// A model API: turns a [`ProviderRequest`] into a stream of
/// [`ProviderEvent`]s.
///
/// The contract:
/// - [`Provider::stream`] returns at once; the work runs as the stream is
///   polled.
/// - The stream ends with exactly one [`ProviderEvent::Done`], also on
///   failure: an API or network error is a `Done` with
///   [`StopReason::Error`](crate::StopReason::Error) and the reason in
///   `error_message`, never a panic or a stream that stops short. A stream
///   that ends without `Done` reaches history as an error message.
/// - The loop reads the stream to its end and does not watch `req.cancel`
///   itself: when it fires, the adapter ends the stream with a `Done` whose
///   stop reason is [`StopReason::Aborted`](crate::StopReason::Aborted).
///
/// # Examples
///
/// A provider that answers every request with the last user message, built
/// with [`answer_stream`], which ends the stream with the answer the async
/// block returns:
///
/// ```
/// use haest_core::{
///     AssistantMessage, AssistantPart, Message, Provider, ProviderEvent, ProviderRequest,
///     ProviderStream, answer_stream,
/// };
///
/// struct Echo;
///
/// impl Provider for Echo {
///     fn id(&self) -> &str {
///         "echo"
///     }
///
///     fn stream(&self, req: ProviderRequest) -> ProviderStream {
///         let said = match req.messages.last() {
///             Some(Message::User(u)) => u.content.clone(),
///             _ => String::new(),
///         };
///         let mut answer = AssistantMessage::start(self.id(), &req.model);
///         answer_stream(|deltas| async move {
///             // A real provider sends each piece as its API streams it.
///             deltas.text(said.as_str());
///             answer.content.push(AssistantPart::text(said));
///             answer
///         })
///     }
/// }
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// use futures::StreamExt;
///
/// let req = ProviderRequest::new("echo-1", vec![Message::user("hello")])
///     .with_system("Repeat the user.");
/// let events: Vec<ProviderEvent> = Echo.stream(req).collect().await;
/// assert_eq!(events[0], ProviderEvent::TextDelta("hello".into()));
/// let Some(ProviderEvent::Done(answer)) = events.last() else {
///     return Err("Done comes last".into());
/// };
/// assert_eq!((answer.text(), answer.provider.as_str()), ("hello".into(), "echo"));
/// # Ok(())
/// # }
/// ```
pub trait Provider: Send + Sync {
    /// Stable id stored on every assistant message ("anthropic", "openrouter", ...).
    fn id(&self) -> &str;
    /// Start the call. Must end with exactly one [`ProviderEvent::Done`], also on failure.
    fn stream(&self, req: ProviderRequest) -> ProviderStream;

    /// Whether [`stream`](Self::stream) would send `req` as the cache
    /// pre-warm it asks for ([`ProviderRequest::prewarm`]): `Ok` when it
    /// would, why not when it would refuse (and send nothing).
    ///
    /// The default refuses every request ([`PrewarmRefused::Unsupported`]):
    /// a provider that sends pre-warms says so here, and its `stream` ends a
    /// pre-warm it refuses with that refusal as its error.
    ///
    /// # Errors
    ///
    /// The [`PrewarmRefused`] that says why `req` cannot be a pre-warm here.
    fn check_prewarm(&self, _req: &ProviderRequest) -> Result<(), PrewarmRefused> {
        Err(PrewarmRefused::Unsupported {
            provider: self.id().to_string(),
        })
    }

    /// Whether [`ThinkingDisplay::Summarized`] needs an
    /// [`effort`](ProviderRequest::effort) to show `model`'s thinking here:
    /// true where a request with none asks for no thinking text (the model
    /// thinks only when an effort turns it on, or the API gives the text
    /// only with one), so a host that starts there with `summarized` and no
    /// effort can say it will show nothing.
    ///
    /// The default says false: a provider that does not answer is not
    /// warned about.
    fn summary_needs_effort(&self, _model: &str) -> bool {
        false
    }

    /// Whether `model`'s reasoning is mandatory here: it thinks whatever a
    /// request says, so [`Effort::Off`] cannot turn it off (the API refuses
    /// it, or the model thinks at its own default). The loop then sends the
    /// cheapest effort the model takes in place of `off` and tells the
    /// human, as for a catalog row whose
    /// [`Reasoning::mandatory`](crate::catalog::Reasoning::mandatory) is set
    /// ([`AgentHooks::on_effort_fitted`](crate::AgentHooks::on_effort_fitted)).
    ///
    /// The default says false: only the catalog row decides.
    fn reasoning_mandatory(&self, _model: &str) -> bool {
        false
    }

    /// Whether `model` is taken to cache the prompt by itself here, whatever
    /// breakpoints a request's [`cache`](ProviderRequest::cache) plan
    /// places: a request's history is then taken to be cached with no
    /// breakpoint on it, for at least five minutes. An assumption, not a
    /// fact a provider reports: haest's providers say true for OpenAI's own
    /// API and for OpenRouter's models that take no breakpoint (but Qwen's),
    /// whose caching OpenRouter does not promise. True is the side to err
    /// on: a caller then asks for a member to be woken whose cache may be
    /// cold, where false would let it read a cold history at full price.
    ///
    /// The default says false: the plan's breakpoints are what is cached.
    fn caches_by_itself(&self, _model: &str) -> bool {
        false
    }
}

crate::plug_ref! {
    /// A [`Provider`], shared: what a [`ResolvedModel`] holds. Built from the
    /// provider itself, or from an `Arc` of one a resolver keeps.
    pub struct ProviderRef(dyn Provider);
    debug(provider, f) { f.debug_tuple("ProviderRef").field(&provider.id()).finish() }
}

mod adapter;
mod answer;
mod reasoning;
mod request;
mod resolve;
#[cfg(test)]
mod tests;
