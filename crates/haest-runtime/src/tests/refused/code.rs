//! A Code program is held to the refused tools: its call of one is answered
//! as refused before any mod is asked, and the tool never runs.

use std::sync::{Arc, atomic::Ordering};

use haest_core::{fs::MemFs, testing::ScriptedProvider};
use haest_settings::Settings;

use super::{Counts, conversation};
use crate::{
    Resume,
    tests::{
        deferral::{connect_stock, run_code},
        hardcoded,
    },
};

/// A mod's tool (the probe) is never one a program may call, so the
/// program calls the MCP test server's read-only tool, which it may.
#[tokio::test]
async fn a_code_program_is_refused_a_refused_tool() {
    let model = ScriptedProvider::new([]);
    let counts = Counts::default();
    let fs = Arc::new(MemFs::new());
    let code = Settings {
        code: true,
        ..hardcoded()
    };
    let rt = conversation(&fs, code, &model, &counts, Resume::New).await;
    let served = connect_stock(&rt).await;
    rt.set_tool_refused("mcp__stock__count", true).unwrap();
    let out = run_code(
        &rt,
        "try { await tools.mcp__stock__count({}); } catch (e) {}",
    )
    .await;
    let ran = served.load(Ordering::SeqCst);
    // The one ask is the Code call's own (main's Code is inside the mods'
    // hooks); the program's call of the refused tool asks none.
    assert_eq!((ran, counts.asked()), (0, 1), "{}", out.content);
}
