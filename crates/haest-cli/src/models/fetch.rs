//! The one place `haest models` downloads: a file of the catalog dir at
//! `catalog_url`, when `update` or `aliases --adopt` asks for it.

use anyhow::{Context, bail};
use haest::providers::http::{Request, ReqwestClient};

/// The most a catalog file may be: models.json is about 42 KB today.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// `<base>/<file>`, downloaded as text.
pub(super) async fn file(base: &str, file: &str) -> anyhow::Result<String> {
    let url = format!("{}/{file}", base.trim_end_matches('/'));
    let res = ReqwestClient::new()
        .send(Request::get(&url))
        .await
        .with_context(|| format!("cannot download {url}"))?;
    if !res.is_success() {
        bail!("{url} answered HTTP {}", res.status);
    }
    let body = res
        .body
        .bytes(MAX_BYTES)
        .await
        .with_context(|| format!("cannot download {url}"))?;
    String::from_utf8(body.to_vec()).with_context(|| format!("{url} is not UTF-8 text"))
}
