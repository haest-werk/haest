//! The one place `haest models` downloads: a file of the catalog dir at
//! `catalog_url`, when `update` or `aliases --adopt` asks for it.

use std::time::Duration;

use anyhow::{Context, bail};
use haest::providers::http::{Request, ReqwestClient};

/// The most a catalog file may be: models.json is about 42 KB today.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// How long a download may take, connect to last byte: a server that
/// never answers ends the command instead of holding it.
const TIMEOUT: Duration = Duration::from_secs(30);

/// `<base>/<file>`, downloaded as text.
pub(super) async fn file(base: &str, file: &str) -> anyhow::Result<String> {
    let url = format!("{}/{file}", base.trim_end_matches('/'));
    // haest's clients take no proxy from the environment
    // (haest-http's `reqwest_builder`): a failure says so.
    let failed = || {
        format!(
            "cannot download {url} (within {}s; haest connects directly, it does not use HTTPS_PROXY)",
            TIMEOUT.as_secs()
        )
    };
    let client = ReqwestClient::configured(|b| b.timeout(TIMEOUT));
    let res = client.send(Request::get(&url)).await.with_context(failed)?;
    if !res.is_success() {
        bail!("{url} answered HTTP {}", res.status);
    }
    let body = res.body.bytes(MAX_BYTES).await.with_context(failed)?;
    String::from_utf8(body.to_vec()).with_context(|| format!("{url} is not UTF-8 text"))
}
