//! WebFetch's prompt model runs on the model a subagent starts on by
//! default: the conversation's current one, a `/model` switch or a resume's
//! saved model included, unless the `subagent_model` setting names one.

use std::sync::Arc;

use haest_core::{
    fs::MemFs,
    testing::{ScriptedProvider, text_answer},
};
use haest_providers::{ModelAliases, ProviderRegistry};
use haest_tools::WebFetchModel;
use tokio_util::sync::CancellationToken;

use super::model_alias::{built_from, settings};
use crate::BuildOptions;

/// B12: after a `/model` switch, WebFetch's prompt runs on the model the
/// switch went to and that model's provider, never the settings' model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_fetch_runs_on_the_model_a_switch_went_to() {
    let beta = ScriptedProvider::new([]);
    let gamma = ScriptedProvider::new([text_answer("on gamma")]);
    let registry = ProviderRegistry::new(|_: &str| None)
        .with_provider("beta", beta.clone())
        .with_provider("gamma", gamma.clone());
    let fs = Arc::new(MemFs::new());
    let s = settings("beta:main", None);
    let mut rt = built_from(
        fs,
        s,
        registry,
        ModelAliases::new(),
        BuildOptions::default(),
    )
    .await
    .unwrap();
    rt.set_model_spec("gamma:next").unwrap();

    let models = rt.agent().deps().shared().models().clone();
    let fetch = crate::fetch_model::fetch_model(models, rt.hooks().clone());
    let out = fetch
        .answer("what?", "page", &CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(out.text, "on gamma");
    let asked: Vec<_> = gamma.requests().into_iter().map(|r| r.model).collect();
    assert_eq!(asked, ["next"]);
    assert!(
        beta.requests().is_empty(),
        "the settings' model is not asked"
    );
    rt.shut_down().await;
}
