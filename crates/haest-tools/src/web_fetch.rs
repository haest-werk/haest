//! WebFetch: one public web page, as an answer to `prompt` (Claude Code's
//! shape, T94 S8): the page itself does not come back; a model the host
//! wires ([`WebFetchTool::with_model`]) reads the page (from `offset` on,
//! for long pages) and answers the prompt from it.
//!
//! Runs in the HOST, never through the workspace: the sandbox has no network on
//! purpose, and this tool is the one narrow door -- GET only, public addresses
//! only ([`crate::net_guard`], checked again on every redirect hop), a byte cap
//! and a timeout. HTML becomes markdown (scripts and styles dropped); other text
//! comes back as it is; an image / PDF / audio / video is attached like a Read of
//! a file. A long page goes through the generic spill to a file the model can
//! Read in pieces.
//!
//! PLUG POINT: [`WebFetchNet`] -- the resolver and the HTTP client, real DNS and
//! a guarded reqwest client unless a host (or a test) injects its own
//! ([`WebFetchNet::unguarded`] says what that gives up). Start from
//! [`WebFetchTool`].

use std::{fmt, time::Duration};

use async_trait::async_trait;
use haest_core::{
    __private::counted,
    Usage,
    error::BoxError,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, opt_count, req_str},
};
use haest_http::HttpClientRef;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    canonical::pick,
    net_guard::{ResolveRef, SystemResolve, host_port},
    read::media_output,
};
use get::guarded_get;
pub(crate) use get::{bounded, capped_body};

mod get;
mod http;

/// How long one WebFetch call may take, every redirect hop and the body
/// included, unless its net says otherwise ([`WebFetchNet::with_timeout`]).
pub const WEB_FETCH_TIMEOUT: Duration = Duration::from_secs(30);

/// How much of a page one prompt run reads, in characters (about 25K
/// tokens): from `offset` on. A longer page says so and names the next
/// `offset`, and the call can be repeated from there.
pub const WEB_FETCH_PROMPT_CHARS: usize = 100_000;

/// The model a WebFetch prompt runs on: the page and the prompt, and the
/// answer, as data. A host wires one with
/// [`WebFetchTool::with_model`]; Claude Code runs a small, fast model here,
/// the runtime its subagent-or-conversation model.
///
/// ```
/// use async_trait::async_trait;
/// use haest_core::{Usage, error::BoxError};
/// use haest_tools::{WebFetchAnswer, WebFetchModel};
/// use tokio_util::sync::CancellationToken;
///
/// /// Hands the page slice back as the answer (a test double, say).
/// struct Echo;
///
/// #[async_trait]
/// impl WebFetchModel for Echo {
///     async fn answer(
///         &self,
///         prompt: &str,
///         content: &str,
///         _cancel: &CancellationToken,
///     ) -> Result<WebFetchAnswer, BoxError> {
///         Ok(WebFetchAnswer {
///             text: format!("{prompt}: {content}"),
///             usage: Usage::default(),
///         })
///     }
/// }
/// ```
#[async_trait]
pub trait WebFetchModel: Send + Sync {
    /// Answer `prompt` from `content` (one [`WEB_FETCH_PROMPT_CHARS`]
    /// slice of the page); `cancel` is the call's turn, and the call
    /// itself is bounded by the implementation (its own timeout besides
    /// the cancel). The answer's usage is booked as the WebFetch call's
    /// own spend. Err says why not, in words the model calling WebFetch
    /// can act on; a failed or cut model call is an Err, never a partial
    /// answer.
    ///
    /// # Errors
    ///
    /// Why no answer came (no model, a timeout, a provider failure).
    async fn answer(
        &self,
        prompt: &str,
        content: &str,
        cancel: &CancellationToken,
    ) -> Result<WebFetchAnswer, BoxError>;
}

/// One prompt run's answer and what the model call spent.
#[derive(Debug, Clone, PartialEq)]
pub struct WebFetchAnswer {
    /// The model's answer text.
    pub text: String,
    /// The model call's usage; its `cost_usd` (priced by the plug when
    /// the provider reports none) becomes the WebFetch call's spend.
    pub usage: Usage,
}

haest_core::plug_ref! {
    /// A [`WebFetchModel`], shared: what a [`WebFetchTool`] runs its
    /// prompt on. Built from the model itself, or from an `Arc` of one.
    pub struct WebFetchModelRef(dyn WebFetchModel);
}
const TEXT_PREFIXES: [&str; 8] = [
    "text/",
    "application/json",
    "application/xml",
    "application/xhtml+xml",
    "application/javascript",
    "application/ld+json",
    "application/rss+xml",
    "application/atom+xml",
];
const SKIPPED_TAGS: [&str; 6] = ["script", "style", "noscript", "iframe", "svg", "template"];

/// A type whose body is text the model reads as is (or as markdown, for HTML).
fn is_text_type(media_type: &str) -> bool {
    TEXT_PREFIXES.iter().any(|p| media_type.starts_with(p)) || media_type.ends_with("+json")
}

/// `html` as markdown: ATX headings, fenced code, no scripts, styles or embeds
/// (`script`, `style`, `noscript`, `iframe`, `svg`, `template`). HTML the
/// converter cannot read comes back as it is.
///
/// ```
/// use haest_tools::markdown_of;
///
/// let md = markdown_of("<h1>Title</h1><script>track()</script><p>Body</p>");
/// assert!(md.starts_with("# Title") && md.contains("Body") && !md.contains("track"));
/// ```
pub fn markdown_of(html: &str) -> String {
    htmd::HtmlToMarkdown::builder()
        .skip_tags(SKIPPED_TAGS.to_vec())
        .build()
        .convert(html)
        .unwrap_or_else(|_| html.to_string())
}

/// WebFetch's two network seams, how names resolve and how a GET is made,
/// and how long a fetch may take ([`with_timeout`](Self::with_timeout)).
///
/// Before every request and every redirect hop the net guard checks the URL
/// ([`assert_public_url`](crate::net_guard::assert_public_url)): an IP-literal
/// URL by its address, a name by what the resolver answers.
/// [`new`](Self::new) (and `Default`, over the system resolver,
/// [`SystemResolve`]) adds WebFetch's own client, which follows no redirect
/// and checks a name again when it connects, so a name that answers public
/// to the guard and private to the client (DNS rebinding) is never reached.
/// A host with its own DNS starts from `new(its_resolver)`.
/// [`unguarded`](Self::unguarded) takes a client of the host's own (its HTTP
/// stack, a test's fake web) and gives that second check up.
#[derive(Clone)]
pub struct WebFetchNet {
    /// Name -> addresses, for the net guard.
    resolve: ResolveRef,
    /// One GET per hop, redirects handed back, never followed.
    http: HttpClientRef,
    /// How long one call may take.
    timeout: Duration,
}

impl WebFetchNet {
    /// The guard over `resolve`, and WebFetch's own client, which resolves
    /// through it when it connects and refuses a name with any blocked
    /// address. Nothing is built until the first fetch.
    pub fn new(resolve: impl Into<ResolveRef>) -> Self {
        let resolve = resolve.into();
        Self {
            http: http::guarded_client(resolve.clone()).into(),
            resolve,
            timeout: WEB_FETCH_TIMEOUT,
        }
    }

    /// A WebFetch call gives up after `timeout`, in place of
    /// [`WEB_FETCH_TIMEOUT`].
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// WebFetch through a client of the host's own, without the check when it
    /// connects: a name that resolves to a public address for the guard and
    /// to a private one when `http` connects (DNS rebinding) is reached.
    ///
    /// The guard still checks every URL and every redirect hop through
    /// `resolve` before `http` is sent it. `http` is sent one GET per hop and
    /// must hand a redirect back instead of following it: a client that
    /// follows one itself fetches a public page's redirect to
    /// `169.254.169.254` unchecked. To keep the rebinding defence, it resolves
    /// names through `resolve` and refuses a blocked address when it connects,
    /// as [`new`](Self::new)'s does. A fake web in a test, which answers from
    /// memory, is the usual reason to use this.
    pub fn unguarded(resolve: impl Into<ResolveRef>, http: impl Into<HttpClientRef>) -> Self {
        Self {
            resolve: resolve.into(),
            http: http.into(),
            timeout: WEB_FETCH_TIMEOUT,
        }
    }
}

impl Default for WebFetchNet {
    fn default() -> Self {
        Self::new(SystemResolve)
    }
}

impl fmt::Debug for WebFetchNet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebFetchNet")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// One prompt run: what to ask the page, where to start reading it, and
/// the model that answers (None: refused, see [`answered`]).
struct PromptRun<'a> {
    prompt: &'a str,
    offset: usize,
    model: Option<&'a WebFetchModelRef>,
}

/// A fetched page, body included: read inside the fetch's bound
/// ([`bounded`]), before any prompt runs.
struct Fetched {
    status: u16,
    ok: bool,
    media_type: String,
    body: Vec<u8>,
}

async fn to_output(
    url: &Url,
    fetched: Fetched,
    run: &PromptRun<'_>,
    ctx: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    let Fetched {
        status,
        ok,
        media_type,
        body,
    } = fetched;
    let head = format!(
        "{url} -- HTTP {status} {media_type}, {}",
        counted(body.len(), "byte")
    );
    if is_text_type(&media_type) || !ok {
        let text = String::from_utf8_lossy(&body);
        let shown = if media_type.contains("html") {
            markdown_of(&text)
        } else {
            text.into_owned()
        };
        if !ok {
            return Ok(ToolOutput {
                content: format!("{head}\n\n{shown}"),
                is_error: true,
                ..Default::default()
            });
        }
        return answered(head, &shown, run, ctx).await;
    }
    let label = url
        .path_segments()
        .and_then(|mut s| s.next_back().map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| host_port(url));
    media_output(body, &media_type, &label, ctx).await
}

/// The text path: `model` reads the page slice from `offset` on and
/// answers `prompt` from it; the page itself never comes back (Claude
/// Code's shape). An empty page, or an offset past its end, is a note,
/// not a model call.
async fn answered(
    head: String,
    text: &str,
    run: &PromptRun<'_>,
    ctx: &ToolContext,
) -> Result<ToolOutput, ToolError> {
    let (prompt, offset, model) = (run.prompt, run.offset, run.model);
    let total = text.chars().count();
    if total == 0 {
        return Ok(ToolOutput::text(format!(
            "{head}\n\n(the page came back empty)"
        )));
    }
    if offset >= total {
        return Ok(ToolOutput::text(format!(
            "{head}\n\n(offset {offset} is past the end of this page's {}; call again with a smaller offset)",
            counted(total, "character")
        )));
    }
    let model = model.ok_or_else(|| {
        ToolError::Failed(
            "WebFetch has no model to run its prompt on: the host wires one with WebFetchTool::with_model"
                .into(),
        )
    })?;
    let start = text
        .char_indices()
        .nth(offset)
        .map_or(text.len(), |(i, _)| i);
    let slice: String = text[start..].chars().take(WEB_FETCH_PROMPT_CHARS).collect();
    let end = offset + slice.chars().count();
    let answer = model
        .answer(prompt, &slice, ctx.cancel())
        .await
        .map_err(|e| ToolError::Failed(e.to_string()))?;
    let more = if end < total {
        format!(
            "\n\n[The model read characters {offset}..{end} of {total}. Call WebFetch again with offset {end} (and the prompt you still need answered) to read the rest.]"
        )
    } else {
        String::new()
    };
    let mut out = ToolOutput::text(format!("{head}\n\n{}{more}", answer.text));
    out.cost_usd = answer.usage.cost_usd;
    Ok(out)
}

/// The WebFetch tool (`WebFetch`, kind `web.fetch`, read-only): the answer
/// to one prompt about one public web page (Claude Code's shape, T94 S8).
///
/// Input: `url` and `prompt` (both required) and `offset`. One GET with
/// redirects followed by hand (at most 5, each hop checked by the net
/// guard), a 5 MB cap on the body (refused, never cut) and a timeout,
/// [`WEB_FETCH_TIMEOUT`] unless the net sets another
/// ([`WebFetchNet::with_timeout`]). For text, the model wired with
/// [`with_model`](Self::with_model) reads the page as markdown ([`markdown_of`])
/// from `offset` characters on ([`WEB_FETCH_PROMPT_CHARS`] at a time) and
/// answers `prompt` from it, so the page itself costs no context of the
/// caller's. An image, PDF, audio or video is attached as media from the
/// caller's own context instead, prompt unrun -- the old behaviour, kept
/// for the pages a model must see. An HTTP error status is an error result
/// with the body. A refusal, a timeout or an interrupt is a
/// [`ToolError::Input`] the model reads.
///
/// # Examples
///
/// Over a fake web, so nothing leaves the process:
///
/// ```
/// use std::net::IpAddr;
///
/// use async_trait::async_trait;
/// use haest_core::{
///     tool::{Tool, ToolContext, input},
///     workspace::ShutWorkspace,
/// };
/// use haest_tools::{
///     Resolve, WebFetchNet, WebFetchTool,
///     http::{BoxError, HttpClient, HttpError, Request, Response},
/// };
/// use serde_json::json;
///
/// /// Every name is one public address that serves one page.
/// struct FakeWeb;
///
/// #[async_trait]
/// impl Resolve for FakeWeb {
///     async fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, BoxError> {
///         Ok(vec!["93.184.215.14".parse()?])
///     }
/// }
///
/// #[async_trait]
/// impl HttpClient for FakeWeb {
///     async fn send(&self, _req: Request) -> Result<Response, HttpError> {
///         let html = "<h1>Hello</h1><script>track()</script>";
///         Ok(Response::new(200, html).with_header("Content-Type", "text/html"))
///     }
/// }
///
/// # #[tokio::main]
/// # async fn main() -> Result<(), BoxError> {
/// /// Answers a prompt by handing the page back, so the example stays honest.
/// struct Echo;
/// #[async_trait]
/// impl haest_tools::WebFetchModel for Echo {
///     async fn answer(&self, prompt: &str, content: &str, _cancel: &tokio_util::sync::CancellationToken)
///         -> Result<haest_tools::WebFetchAnswer, haest_core::error::BoxError> {
///         Ok(haest_tools::WebFetchAnswer { text: format!("{prompt}: {content}"), usage: haest_core::Usage::default() })
///     }
/// }
/// let tool = WebFetchTool::new(WebFetchNet::unguarded(FakeWeb, FakeWeb)).with_model(Echo);
/// let ctx = ToolContext::new("/", ShutWorkspace);
/// let call = json!({"url": "https://example.test/", "prompt": "what is here?"});
/// let out = tool.execute(input(call)?, &ctx).await?;
/// assert!(out.content.contains("# Hello") && !out.content.contains("track"));
///
/// // A private address is refused before any request is made.
/// let call = input(json!({"url": "http://127.0.0.1:8080/admin"}))?;
/// assert!(tool.execute(call, &ctx).await.is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct WebFetchTool {
    net: WebFetchNet,
    model: Option<WebFetchModelRef>,
}

impl WebFetchTool {
    /// WebFetch over `net`, prompts unrun until [`with_model`](Self::with_model).
    pub fn new(net: WebFetchNet) -> Self {
        Self { net, model: None }
    }

    /// The model its prompt runs on ([`WebFetchModel`]): without one, a
    /// text page is refused rather than returned raw (Claude Code's
    /// shape: the prompt always runs).
    #[must_use]
    pub fn with_model(mut self, model: impl Into<WebFetchModelRef>) -> Self {
        self.model = Some(model.into());
        self
    }
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new(WebFetchNet::default())
    }
}

#[async_trait]
impl Tool for WebFetchTool {
    fn name(&self) -> &str {
        "WebFetch"
    }
    fn kind(&self) -> &str {
        "web.fetch"
    }
    fn read_only(&self) -> bool {
        true
    }
    fn description(&self) -> String {
        "Fetch one public web page (http/https GET) and run your prompt on it with a model, returning the model's answer about the page: the page itself does not come back, so ask for what you need. HTML is read as markdown, other text as it is. For a long page, call again with offset to read further characters. An image or PDF is attached instead so you can see it (your prompt is not run on it). Private and local network addresses are refused.".into()
    }
    fn prompt_guide(&self) -> Option<String> {
        Some("Use WebFetch to ask something of a web page whose URL you have: give it a prompt describing what to extract.".into())
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {"type": "string", "description": "The full http(s) URL"},
                "prompt": {"type": "string", "description": "The prompt to run on the fetched content: what information to extract from the page"},
                "offset": {"type": "integer", "description": "Character offset to start reading the page from, for long pages (default 0)"}
            },
            "required": ["url", "prompt"]
        })
    }
    fn canonical_input(&self, input: &JsonMap) -> JsonMap {
        pick(
            input,
            &[("url", "url"), ("prompt", "prompt"), ("offset", "offset")],
        )
    }
    async fn execute(&self, input: JsonMap, ctx: &ToolContext) -> Result<ToolOutput, ToolError> {
        let raw = req_str(&input, "url")?;
        let prompt = req_str(&input, "prompt")?;
        let offset = opt_count(&input, "offset")?.unwrap_or(0) as usize;
        let url = Url::parse(raw)
            .map_err(|e| ToolError::Input(format!("\"{raw}\" is not a valid URL: {e}")))?;
        // The fetch and its body read share the net's bound (a server
        // that stalls the body is cut there); the prompt run after it is
        // the model's own bound (its plug times out and takes the turn's
        // cancel), not the fetch's.
        let (at, fetched) = bounded(ctx, "fetch", self.net.timeout, async {
            let (res, at) = guarded_get(&url, &self.net).await?;
            let media_type = res
                .header("content-type")
                .unwrap_or("application/octet-stream")
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let fetched = Fetched {
                status: res.status,
                ok: res.is_success(),
                media_type,
                body: capped_body(res).await?,
            };
            Ok::<_, ToolError>((at, fetched))
        })
        .await?;
        let run = PromptRun {
            prompt,
            offset,
            model: self.model.as_ref(),
        };
        to_output(&at, fetched, &run, ctx).await
    }
}

#[cfg(test)]
mod tests;
