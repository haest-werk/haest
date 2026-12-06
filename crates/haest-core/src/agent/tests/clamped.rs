//! A model call the provider sent again at a lower output cap reaches the
//! human once, through the hooks' warning, naming both caps.

use std::sync::Arc;

use futures::stream;

use super::*;
use crate::{
    SharedDeps, Tools,
    provider::{Provider, ProviderEvent, ProviderRequest, ProviderStream},
};

struct Clamping;

impl Provider for Clamping {
    fn id(&self) -> &str {
        "clamping"
    }

    fn stream(&self, _req: ProviderRequest) -> ProviderStream {
        Box::pin(stream::iter([
            ProviderEvent::MaxTokensClamped {
                from: Some(4096),
                to: 1234,
            },
            ProviderEvent::Done(text_answer("hi")),
        ]))
    }
}

#[tokio::test]
async fn a_clamped_call_is_one_warning_naming_both_caps() {
    let hooks = Arc::new(TestHooks::default());
    let resolver = |spec: &str| Ok(crate::provider::ResolvedModel::new(Clamping, spec));
    let shared = SharedDeps::new(resolver, "/", ShutWorkspace).with_hooks(hooks.clone());
    let mut agent = Agent::new(
        AgentDeps::new(shared, Tools::new(), "sys"),
        AgentOptions::new("clamping:m"),
    );
    collect(&mut agent, "one").await;
    let warnings = hooks.warnings.lock().unwrap().clone();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("4096") && warnings[0].contains("1234"));
}
