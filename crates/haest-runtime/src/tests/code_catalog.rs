//! The `code_catalog` setting: what Code's description lists of the MCP
//! tools deferral holds back. `all` (the default) lists them as they arrive;
//! `deferred` leaves them out, a line per configured server stands for
//! them, and a program finds them with `describe('mcp__<server>__*')`.

use std::sync::Arc;

use haest_core::fs::MemFs;
use haest_mcp::{McpServerConfig, McpTransport};
use haest_settings::{CodeCatalog, Settings};

use super::{
    deferral::{connect_stock, run_code},
    hardcoded, openrouter_key,
};
use crate::{BuildOptions, Runtime, RuntimeInputs, World, build, testkit::Recorded};

/// A conversation with Code on, `catalog` as given, and the MCP server
/// `stock` configured: a stdio server, which a host's own files cannot run,
/// so its tools arrive only when the test connects it.
async fn with_stock_configured(catalog: CodeCatalog) -> Runtime<Recorded> {
    let settings = Settings {
        code: true,
        code_catalog: catalog,
        ..hardcoded()
    };
    let stock = McpServerConfig::new("stock", McpTransport::stdio("stock-server"));
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(openrouter_key())
        .with_mcp_servers([stock]);
    build(
        inputs,
        Recorded::default(),
        crate::testkit::Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap()
}

/// Code's description, as the model's list carries it.
fn code_description(rt: &Runtime<Recorded>) -> String {
    let tools = rt.agent().deps().tools().tools();
    tools
        .iter()
        .find(|t| t.name() == "Code")
        .expect("Code is on")
        .description()
}

#[tokio::test]
async fn by_default_code_lists_a_deferred_servers_tools_as_they_arrive() {
    let rt = with_stock_configured(CodeCatalog::default()).await;
    let before = code_description(&rt);
    connect_stock(&rt).await;
    let after = code_description(&rt);
    assert_ne!(after, before);
    assert!(after.contains("mcp__stock__count("), "{after}");
}

#[tokio::test]
async fn the_deferred_catalog_keeps_its_bytes_and_a_program_finds_the_tools_by_pattern() {
    let rt = with_stock_configured(CodeCatalog::Deferred).await;
    let before = code_description(&rt);
    assert!(before.contains("mcp__stock__*"), "{before}");
    // Before the server's tools are there, describe says so: never an empty answer.
    let early = run_code(
        &rt,
        "try { describe('mcp__stock__*') } catch (e) { return }
         throw new Error('answered')",
    )
    .await;
    assert!(!early.is_error, "{}", early.content);

    connect_stock(&rt).await;
    assert_eq!(code_description(&rt), before, "the same bytes");
    assert!(!before.contains("mcp__stock__count"), "{before}");
    // The program finds the tool's name in the signatures, then calls it.
    let out = run_code(
        &rt,
        "const [, name] = describe('mcp__stock__*').match(/^(mcp__stock__\\w+)\\(/m)
         if (!TOOL_NAMES.includes(name)) throw new Error(`${name} not in TOOL_NAMES`)
         const n = await tools[name]({})
         if (n !== '3') throw new Error(`answered ${n}`)",
    )
    .await;
    assert!(!out.is_error, "{}", out.content);
}
