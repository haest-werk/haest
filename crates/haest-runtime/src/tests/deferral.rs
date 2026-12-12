//! A resumed conversation goes on with the deferred tools it was using: what
//! its history called is loaded, so the model does not have to find it again.
//! A Code program reaches the deferred tools too.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use haest_core::{
    Message, ShutWorkspace, ToolContext, ToolOutput, deferred_tools::DeferMode, fs::MemFs,
    session::SessionRecord, testing::tool_answer,
};
use haest_settings::Settings;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, InitializeResult,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, Tool as McpTool,
        ToolAnnotations,
    },
    service::RequestContext,
};
use serde_json::json;

use super::{hardcoded, keyed_with};
use crate::{BuildOptions, Resume, Runtime, testkit::Recorded};

/// A mod file that adds a tool named as an MCP tool is: one that defers.
const WEATHER_MOD: &str =
    "export default (haest) => haest.tool({ name: 'mcp__x__weather', execute: () => 'sunny' })";
const WEATHER: &str = "mcp__x__weather";

fn advertised(rt: &Runtime<Recorded>) -> Vec<String> {
    let tools = rt.agent().deps().tools().tools();
    tools.iter().map(|t| t.name().to_string()).collect()
}

#[tokio::test]
async fn a_resumed_conversation_keeps_the_deferred_tools_its_history_called() {
    let fs = Arc::new(MemFs::from_files([(
        "/h/.config/haest/mods/weather.js",
        WEATHER_MOD,
    )]));
    let grow = Settings {
        mods: true,
        deferred_tools: DeferMode::Grow,
        ..hardcoded()
    };
    let rt = keyed_with(&fs, grow.clone(), BuildOptions::default()).await;
    let before = advertised(&rt);
    assert!(
        before.contains(&"ToolSearch".to_string()) && !before.contains(&WEATHER.to_string()),
        "a new conversation finds it through ToolSearch: {before:?}"
    );
    let called = tool_answer(&[("c1", WEATHER, json!({}))]);
    rt.hooks().append(&SessionRecord::Message {
        t: 1,
        n: None,
        message: Message::Assistant(called),
    });
    rt.hooks().flush().await;

    let resume = BuildOptions {
        resume: Resume::Id(rt.session_id()),
        ..BuildOptions::default()
    };
    let back = keyed_with(&fs, grow, resume).await;
    assert!(
        advertised(&back).contains(&WEATHER.to_string()),
        "{:?}",
        advertised(&back)
    );
}

/// An MCP server in this process with one read-only tool, `count`, answering
/// `3`; it counts the calls it answered.
#[derive(Clone)]
struct Stock(Arc<AtomicUsize>);

impl ServerHandler for Stock {
    fn get_info(&self) -> InitializeResult {
        InitializeResult::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let schema = json!({"type": "object", "properties": {}});
        let schema = Arc::new(schema.as_object().unwrap().clone());
        let count = McpTool::new("count", "Count the items in stock", schema)
            .with_annotations(ToolAnnotations::new().read_only(true));
        Ok(ListToolsResult::with_all_items(vec![count]))
    }

    async fn call_tool(
        &self,
        _: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(CallToolResult::success(vec![ContentBlock::text("3")]).into())
    }
}

/// Connect [`Stock`] to `rt` as the MCP server `stock`, in this process:
/// the count of the calls it answers.
pub(super) async fn connect_stock(rt: &Runtime<Recorded>) -> Arc<AtomicUsize> {
    let served = Arc::default();
    let stock = Stock(Arc::clone(&served));
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        if let Ok(running) = stock.serve(server).await {
            let _ = running.waiting().await;
        }
    });
    rt.mcp()
        .connect_transport("stock", client, &Default::default())
        .await;
    served
}

/// `program` run by the Code tool the model would call.
pub(super) async fn run_code(rt: &Runtime<Recorded>, program: &str) -> ToolOutput {
    let callable = rt.agent().deps().tools().callable();
    let code = callable.iter().find(|t| t.name() == "Code").unwrap();
    let input = json!({ "code": program });
    let ctx = ToolContext::new("/w", ShutWorkspace);
    code.execute(input.as_object().unwrap().clone(), &ctx)
        .await
        .unwrap()
}

/// Deferral keeps a read-only MCP tool out of the model's list, not out of a
/// Code program's: the program sees it in `TOOL_NAMES` and calls it.
#[tokio::test]
async fn a_code_program_calls_a_read_only_mcp_tool_that_is_deferred() {
    let fs = Arc::new(MemFs::new());
    let code = Settings {
        code: true,
        ..hardcoded()
    };
    assert_eq!(code.deferred_tools, DeferMode::Grow, "the default deferral");
    let rt = keyed_with(&fs, code, BuildOptions::default()).await;
    connect_stock(&rt).await;
    let advertised: Vec<String> = (rt.agent().deps().tools().tools().iter())
        .map(|t| t.name().to_string())
        .collect();
    assert!(
        !advertised.contains(&"mcp__stock__count".to_string()),
        "it is deferred: {advertised:?}"
    );

    // The program throws unless the tool is listed and answers.
    let out = run_code(
        &rt,
        "if (!TOOL_NAMES.includes('mcp__stock__count')) throw new Error('not listed');
         const n = await tools.mcp__stock__count({});
         if (n !== '3') throw new Error(`answered ${n}`);",
    )
    .await;
    assert!(!out.is_error, "{}", out.content);
}
