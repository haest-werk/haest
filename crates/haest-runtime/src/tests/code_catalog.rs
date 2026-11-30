//! The `code_catalog` setting: what Code's description lists of the tools
//! of the configured MCP servers while deferral is on. `all` (the default)
//! lists them as they arrive; `deferred` leaves them out, a line per server
//! stands for them, and a program finds them with
//! `describe('mcp__<server>__*')`; `auto` leaves them out only past
//! `code_catalog_tokens`.

use std::sync::Arc;

use haest_core::{ChildEnv, WorkspaceMode, deferred_tools::DeferMode, fs::MemFs};
use haest_mcp::{McpServerConfig, McpTransport};
use haest_settings::{BuiltinTools, CodeCatalog, Settings};
use serde_json::json;

use super::{
    deferral::{connect_stock, run_code},
    hardcoded, openrouter_key,
};
use crate::{BuildOptions, Runtime, RuntimeInputs, World, build, testkit::Recorded};

/// Nothing answers there: the server is configured and fails to connect,
/// so its tools arrive only when the test connects it.
fn unreachable(name: &str) -> McpServerConfig {
    McpServerConfig::new(name, McpTransport::http("http://127.0.0.1:9/mcp"))
}

/// A conversation over a host's own files with Code on, `settings` over
/// that, and `servers` configured.
async fn built(settings: Settings, servers: Vec<McpServerConfig>) -> Runtime<Recorded> {
    let settings = Settings {
        code: true,
        ..settings
    };
    let inputs = RuntimeInputs::new(settings, World::files(Arc::new(MemFs::new())))
        .with_keys(openrouter_key())
        .with_mcp_servers(servers);
    build(
        inputs,
        Recorded::default(),
        crate::testkit::Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap()
}

/// [`built`] with `catalog` and the server `stock` configured.
async fn with_stock_configured(catalog: CodeCatalog) -> Runtime<Recorded> {
    let settings = Settings {
        code_catalog: catalog,
        ..hardcoded()
    };
    built(settings, vec![unreachable("stock")]).await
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

/// A host's own files start no process: a configured stdio server never
/// starts there, so Code's description has no line for it.
#[tokio::test]
async fn a_server_the_world_will_not_start_gets_no_line() {
    let settings = Settings {
        code_catalog: CodeCatalog::Deferred,
        ..hardcoded()
    };
    let stdio = McpServerConfig::new("local", McpTransport::stdio("local-server"));
    let rt = built(settings, vec![stdio, unreachable("remote")]).await;
    let description = code_description(&rt);
    assert!(!description.contains("mcp__local__"), "{description}");
    assert!(description.contains("mcp__remote__*"), "{description}");
}

/// Under `grow` a tool the model loads joins the model's list; Code's
/// stays as it was, the tool still behind its server's line.
#[tokio::test]
async fn a_tool_the_model_loads_stays_behind_its_servers_line() {
    let grow = Settings {
        code_catalog: CodeCatalog::Deferred,
        deferred_tools: DeferMode::Grow,
        ..hardcoded()
    };
    let rt = built(grow, vec![unreachable("stock")]).await;
    connect_stock(&rt).await;
    let before = code_description(&rt);
    let callable = rt.agent().deps().tools().callable();
    let count = callable
        .iter()
        .find(|t| t.name() == "mcp__stock__count")
        .expect("deferred, and callable by name");
    let ctx = haest_core::ToolContext::new("/w", haest_core::ShutWorkspace);
    let input = json!({}).as_object().cloned().unwrap_or_default();
    count.execute(input, &ctx).await.unwrap();
    let advertised = rt.agent().deps().tools().tools();
    assert!(
        advertised.iter().any(|t| t.name() == "mcp__stock__count"),
        "called by name, it is loaded"
    );
    assert_eq!(code_description(&rt), before);
}

/// A world that starts processes starts a configured stdio server, so the
/// server has its line.
#[tokio::test]
async fn a_stdio_server_where_processes_start_keeps_its_line() {
    let dir = std::env::temp_dir().join(format!("haest-code-catalog-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let settings = Settings {
        code: true,
        code_catalog: CodeCatalog::Deferred,
        workspace: WorkspaceMode::Real,
        tools: BuiltinTools {
            read: true,
            ..BuiltinTools::NONE
        },
        data_dir: dir.join("data"),
        ..Settings::bare(dir.clone(), dir.clone())
    };
    // Configured, so it has a line whether or not it answers.
    let stdio = McpServerConfig::new("local", McpTransport::stdio("haest-no-such-server"));
    let inputs = RuntimeInputs::new(settings, World::disk(ChildEnv::default()))
        .with_keys(openrouter_key())
        .with_mcp_servers(vec![stdio]);
    let rt = build(
        inputs,
        Recorded::default(),
        crate::testkit::Deny,
        BuildOptions::default(),
    )
    .await
    .unwrap();
    let description = code_description(&rt);
    drop(rt);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(description.contains("mcp__local__*"), "{description}");
}

/// Code's description with the server `stock` configured and connected,
/// as `catalog` and a list budget of `tokens` give it.
async fn connected(catalog: CodeCatalog, tokens: usize) -> String {
    let s = Settings {
        code_catalog: catalog,
        code_catalog_tokens: tokens,
        ..hardcoded()
    };
    let rt = built(s, vec![unreachable("stock")]).await;
    connect_stock(&rt).await;
    code_description(&rt)
}

/// `auto` lists a server's tools while the list fits `code_catalog_tokens`,
/// the same bytes as `all`; a budget too small for them takes the server
/// out, to its line.
#[tokio::test]
async fn auto_lists_until_the_budget_is_too_small_and_the_setting_moves_it() {
    let roomy = connected(CodeCatalog::Auto, 3_000).await;
    let all = connected(CodeCatalog::All, 3_000).await;
    assert_eq!(roomy, all, "fits: as all");
    assert!(roomy.contains("mcp__stock__count("), "{roomy}");
    // Too small for stock's line next to the `+1 more: Read` that cuts
    // Read's (too big for any list of it).
    let tight = connected(CodeCatalog::Auto, 20).await;
    assert!(!tight.contains("mcp__stock__count"), "{tight}");
    assert!(tight.contains("mcp__stock__*"), "{tight}");
}

/// `code_catalog_tokens = 0` is no budget: `all` and `auto` list every
/// tool and cut none, the bytes a budget far past the list gives.
#[tokio::test]
async fn no_budget_lists_every_tool_in_all_and_auto() {
    let roomy = connected(CodeCatalog::All, 1_000_000).await;
    assert!(roomy.contains("Read("), "{roomy}");
    assert!(roomy.contains("mcp__stock__count("), "{roomy}");
    assert!(!roomy.lines().any(|l| l.starts_with('+')), "{roomy}");
    for catalog in [CodeCatalog::All, CodeCatalog::Auto] {
        assert_eq!(connected(catalog, 0).await, roomy, "{catalog:?}");
    }
}
