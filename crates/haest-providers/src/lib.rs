//! Model API adapters for haest: the providers that turn one model call into
//! an HTTP request and stream the answer back.
//!
//! Each adapter implements haest-core's [`Provider`]. It takes a neutral
//! [`ProviderRequest`] (model, system prompt, messages, tools, effort, a
//! cancellation token), POSTs it in its API's wire format, and streams
//! [`ProviderEvent`]s as the server sends them: text and thinking deltas, the
//! start of each tool call, and last, exactly once, `Done` with the whole
//! [`AssistantMessage`].
//!
//! | Wire dialect | Provider | Used by |
//! |---|---|---|
//! | Anthropic Messages | [`AnthropicProvider`] | `anthropic`, a `"type": "anthropic"` entry of providers.json |
//! | OpenAI Chat Completions | [`CompatProvider`] | `openrouter`, `mistral`, `paperinstruments`, a `"type": "openai"` entry: any OpenAI-compatible server |
//! | OpenAI Responses | [`ResponsesProvider`] | `openai`, a `"type": "openai-responses"` entry |
//!
//! # Where it fits
//!
//! Through the facade this crate is `haest::providers` (the `providers`
//! feature, on by default); the request and event types are haest-core's
//! (`haest::core`). Depend on `haest-providers` directly when you want the
//! model calls without the rest of haest: your own loop, a one-shot
//! completion, a model picker over the [`Catalog`].
//!
//! The entry points:
//!
//! - [`ProviderRegistry`]: a `provider:model` spec in, a live provider out. It
//!   is haest-core's [`ModelResolver`], what the agent loop asks for a model.
//! - [`AnthropicProvider`], [`CompatProvider`], [`ResponsesProvider`]: build
//!   one yourself to set every option.
//! - [`Catalog`]: the models haest knows, and what each accepts.
//! - [`http::HttpClient`]: how every request travels (PLUG POINT). The
//!   default is [`http::HttpClientRef::default`]: the process's shared
//!   `ReqwestClient` (the `reqwest` feature).
//! - [`RoutingScopes`]: OpenRouter provider routing, resolved per request
//!   ([`parse_routing`] reads it from a host's JSON).
//!
//! # Picking a model
//!
//! A model is named by a spec, `provider:model`:
//! `openrouter:anthropic/claude-sonnet-5.5`, `anthropic:claude-opus-5-5`,
//! `openai:gpt-6.1-sol`, or `local:qwen3-coder` for a providers.json entry
//! named `local`. Everything after the first `:` is the provider's own model
//! id, sent as is. [`Catalog::builtin`] lists the models haest knows; a spec
//! outside it works too, with nothing known about it.
//!
//! A name without a `:` is one of the host's model aliases ([`ModelAliases`]:
//! haest has none of its own) or a catalog model id without its provider
//! (`glm-5.4`): the registry's
//! [`model_spec_for`](haest_core::ModelResolver::model_spec_for) turns it into the spec
//! of the first provider that serves the model and that the registry can
//! use (it has the key: a built-in's, or the `apiKeyEnv` a providers.json
//! entry names; an entry that names none can always be used).
//!
//! The built-in providers ask the host's [`KeySource`] for a key and an
//! optional base URL, by these names:
//!
//! | Provider | Key | Base URL (optional) |
//! |---|---|---|
//! | `anthropic` | `ANTHROPIC_API_KEY` | `ANTHROPIC_BASE_URL` |
//! | `openai` | `OPENAI_API_KEY` | `OPENAI_BASE_URL` |
//! | `openrouter` | `OPENROUTER_API_KEY` | `OPENROUTER_BASE_URL` |
//! | `mistral` | `MISTRAL_API_KEY` | `MISTRAL_BASE_URL` |
//! | `paperinstruments` | `PAPERINSTRUMENTS_API_KEY` | `PAPERINSTRUMENTS_BASE_URL` |
//!
//! This crate never reads the process environment: the host answers those
//! names from wherever it keeps keys (a `HashMap<String, String>`, a closure,
//! a vault). A missing key is an error when its provider is first resolved,
//! not before.
//!
//! A provider fails as `Unavailable`, with the reason, when:
//!
//! - the host knows why it has no key or base URL although it set one (a
//!   command meant to print it failed) and says so with
//!   [`KeySource::why_none`](haest_core::KeySource::why_none). The vendor's
//!   own URL never stands in for a base URL the host meant;
//! - a base URL has an `@` past its host: a password holding an unescaped
//!   `/`, `?` or `#` ends the host a URL parser reads there, so it goes in
//!   percent-encoded (`/` as `%2F`);
//! - a base URL has no host (`https:///v1`, what an empty `${HOST}` makes).
//!
//! # Plugging in your own HTTP client
//!
//! Every provider sends one POST with a JSON body and reads the answer as a
//! byte stream of server-sent events. Implement [`http::HttpClient`] to send
//! it somewhere else: a gateway over a unix socket, a recorder, a fake for
//! tests. The provider keeps the rest: headers, retries, SSE parsing, error
//! messages.
//!
//! This example answers every call with one canned Chat Completions stream,
//! resolves an OpenRouter spec over it and reads the answer, offline:
//!
//! ```
//! use std::collections::HashMap;
//!
//! use futures::StreamExt;
//! use haest_core::{Message, ModelError, ProviderEvent, ProviderRequest, StopReason};
//! use haest_providers::{
//!     ProviderRegistry,
//!     http::{HttpClient, HttpError, Request, Response, async_trait},
//! };
//!
//! /// Answers every request with the same stream. A real client would send
//! /// `req` over its own connection.
//! struct Canned;
//!
//! #[async_trait]
//! impl HttpClient for Canned {
//!     async fn send(&self, req: Request) -> Result<Response, HttpError> {
//!         assert_eq!(req.url, "https://openrouter.ai/api/v1/chat/completions");
//!         assert_eq!(req.header("authorization"), Some("Bearer sk-test"));
//!         let sse = concat!(
//!             "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello!\"}}]}\n\n",
//!             "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
//!             "data: [DONE]\n\n",
//!         );
//!         Ok(Response::new(200, sse).with_header("content-type", "text/event-stream"))
//!     }
//! }
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), ModelError> {
//!     // The host answers key names; here from a map.
//!     let keys = HashMap::from([("OPENROUTER_API_KEY".to_string(), "sk-test".to_string())]);
//!     let registry = ProviderRegistry::new(keys).with_http(Canned);
//!
//!     let resolved = registry.resolve("openrouter:anthropic/claude-sonnet-5.5")?;
//!     assert_eq!(resolved.model(), "anthropic/claude-sonnet-5.5");
//!
//!     let request = ProviderRequest::new(resolved.model(), vec![Message::user("Say hello.")])
//!         .with_system("You are terse.");
//!     let mut stream = resolved.provider().stream(request);
//!     while let Some(event) = stream.next().await {
//!         match event {
//!             ProviderEvent::TextDelta(text) => print!("{text}"),
//!             ProviderEvent::Done(message) => {
//!                 assert_eq!(message.text(), "Hello!");
//!                 assert_eq!(message.stop_reason, StopReason::EndTurn);
//!             }
//!             _ => {}
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! Everything an implementation names is in [`http`] (the haest-http crate,
//! re-exported): the trait, its types, the `async_trait` macro it is declared
//! with, and `Bytes`. A host needs no other crate for it.
//!
//! # providers.json
//!
//! More providers come from a JSON object, one entry per provider name. The
//! haest CLI reads it from `<config dir>/providers.json` with
//! [`load_custom_providers`]; a host may build [`CustomProviders`] itself, or
//! hand the registry one entry written in Rust
//! ([`ProviderRegistry::with_custom_provider`]) or a provider of its own
//! ([`ProviderRegistry::with_provider`]). [`CustomProviderConfig`] describes
//! every key:
//!
//! ```json
//! {
//!   "local": {
//!     "type": "openai",
//!     "baseURL": "http://localhost:1234/v1",
//!     "apiKeyEnv": "LOCAL_LLM_KEY",
//!     "reasoningEffort": { "efforts": ["low", "medium", "high"], "mandatory": false },
//!     "pricing": { "qwen3-coder": { "input": 0, "cachedInput": 0, "output": 0 } }
//!   },
//!   "gateway": {
//!     "type": "anthropic",
//!     "baseURL": "https://llm-gateway.example.com",
//!     "apiKeyEnv": "GATEWAY_API_KEY",
//!     "headers": { "X-Team": "platform" },
//!     "sessionHeader": "x-session-id"
//!   }
//! }
//! ```
//!
//! With that file, `local:qwen3-coder` and `gateway:claude-opus-5-5` resolve
//! like the built-ins; the gateway gets each conversation's session id in
//! `x-session-id`, so it can keep a conversation on one upstream. An entry
//! is checked when its provider is first resolved, so a bad entry fails only
//! its own specs. An entry named like a built-in (`openrouter`) replaces it.
//!
//! # Failure, retries and cancellation
//!
//! A provider's stream never errors and always ends with exactly one
//! [`ProviderEvent::Done`]. A request the server refused, a body that broke
//! off or an error event in the stream ends it with a message whose
//! `stop_reason` is [`StopReason::Error`] and whose `error_message` says why
//! (for a refusal, `"<status> <the API's own message>"`). The text and
//! thinking that arrived are kept; no tool call is, since one may be cut off.
//!
//! A request is retried the way the official SDKs do ([`RetryPolicy`]); once
//! the answer has started streaming, nothing is retried. Cancelling the
//! request's [`ProviderRequest::cancel`] token stops the wait, the retries and
//! the stream, and `Done` arrives with [`StopReason::Aborted`].
//!
//! # Features
//!
//! - `reqwest` (default): the default client, haest-http's shared
//!   `ReqwestClient`. Off, no reqwest, rustls or ring is built, and a
//!   provider or registry not handed a client refuses to send, saying so in
//!   the message's `error_message`: what a host that sends through its own
//!   HTTP stack wants.
//! - `testing`: the `testing` module, fakes for tests in other crates: an
//!   [`http::HttpClient`] that answers from a script and records every
//!   request, and builders for SSE bodies in each dialect. For
//!   `dev-dependencies` only: like every `testing` module and feature in
//!   haest, it is outside semver.
//!
//! [`Provider`]: haest_core::provider::Provider
//! [`ProviderRequest`]: haest_core::provider::ProviderRequest
//! [`ProviderRequest::cancel`]: haest_core::provider::ProviderRequest::cancel
//! [`ProviderEvent`]: haest_core::provider::ProviderEvent
//! [`ProviderEvent::Done`]: haest_core::provider::ProviderEvent::Done
//! [`ModelResolver`]: haest_core::provider::ModelResolver
//! [`AssistantMessage`]: haest_core::messages::AssistantMessage
//! [`StopReason::Error`]: haest_core::messages::StopReason::Error
//! [`StopReason::Aborted`]: haest_core::messages::StopReason::Aborted
//! [`KeySource`]: haest_core::KeySource

#![cfg_attr(docsrs, feature(doc_cfg))]

mod aliases;
mod anthropic;
mod cache;
mod catalog;
mod compat;
mod driver;
mod estimate;
mod facts;
mod openai_media;
mod registry;
mod responses;
mod retry;
mod routing;
mod send;
mod spelling;
mod sse;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod web_search;

/// How every model request travels: the haest-http crate, everything a host
/// needs to bring its own [`HttpClient`](http::HttpClient).
#[doc(inline)]
pub use haest_http as http;

#[cfg(test)]
mod driver_tests;
#[cfg(test)]
mod effort_tests;
#[cfg(test)]
mod estimate_tests;
#[cfg(test)]
mod media_tests;
#[cfg(test)]
mod side_question_tests;
#[cfg(test)]
mod stall_tests;
#[cfg(test)]
mod tool_changes_tests;
#[cfg(test)]
mod users_in_a_row_tests;

pub use aliases::{Alias, AliasError, ModelAliases, ModelSelector, ResolvedAliases};
pub use anthropic::{AnthropicOptions, AnthropicProvider};
pub use catalog::{Catalog, CatalogInstallError, CatalogSource, PublishedCatalogError};
pub use compat::{CompatFlavor, CompatOptions, CompatProvider};
pub use facts::CatalogFacts;
pub use registry::{
    CustomProviderConfig, CustomProviders, Dialect, EntryProblem, ProviderRegistry,
    ProvidersFileError, UnknownKey, load_custom_providers,
};
pub use responses::{ResponsesOptions, ResponsesProvider};
pub use retry::RetryPolicy;
pub use routing::{
    ProjectRouting, ProviderRouting, RoutingOverride, RoutingPriority, RoutingRule, RoutingScopes,
    parse_routing,
};
pub use send::{HEADERS_TIMEOUT, STALL_TIMEOUT};

#[doc(hidden)]
pub mod __private;

/// A tool result's text as every dialect sends it: never empty.
pub(crate) fn result_text(msg: &haest_core::messages::ToolResultMessage) -> &str {
    if msg.content.is_empty() {
        "(empty)"
    } else {
        &msg.content
    }
}
