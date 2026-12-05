use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use haest_core::{
    Tools,
    tool::{ToolError, input},
    workspace::WorkspaceMode,
};
use haest_mods::{ApprovalDecision, CommandOutcome, Mod, ModToolCall, Mods};
use serde_json::json;

use super::{JsMod, ModLoadError};
use crate::{VmCaps, testkit::*};

const GUARD_TS: &str = r#"
interface Call { name: string; input: Record<string, unknown>; readOnly: boolean }
type Verdict = { deny: string } | undefined
const DANGER: RegExp = /rm -rf \//
export default function (haest: { on(event: string, fn: (call: Call) => Verdict): void }): void {
  haest.on('tool.before', (call: Call): Verdict =>
    call.name === 'Bash' && DANGER.test(String(call.input.command)) ? { deny: 'not on my watch' } : undefined)
}
"#;

/// `mods` with one file mod loaded from `source`.
async fn with_mod(ui: Arc<TestUi>, file: &str, source: &str) -> Mods {
    let haest = env(ui, WorkspaceMode::Sandbox);
    let m = js(file, source, &haest).await.expect("the mod loads");
    Mods::new(haest, [m])
}

#[tokio::test]
async fn a_ts_mod_denies_rm_rf_root_in_bash_and_lets_everything_else_run() {
    let mods = with_mod(TestUi::new(), "guard.ts", GUARD_TS).await;
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    match tools[0]
        .execute(input(json!({"command": "rm -rf /"})).unwrap(), &ctx())
        .await
    {
        Err(ToolError::Input(m)) => assert!(m.contains("not on my watch")),
        other => panic!("not refused: {other:?}"),
    }
    tools[0]
        .execute(input(json!({"command": "ls"})).unwrap(), &ctx())
        .await
        .unwrap();
    assert_eq!(bash.ran().len(), 1);
}

#[tokio::test]
async fn a_mod_adds_a_tool_that_runs_in_its_runtime() {
    let source = r#"export default function (haest) {
      haest.tool({ name: 'Shout', description: 'louder', readOnly: true,
        parameters: { type: 'object', properties: { v: { type: 'string' } } },
        execute: async (input, ctx) => ({ content: String(input.v).toUpperCase() + '@' + ctx.cwd }) })
    }"#;
    let mods = with_mod(TestUi::new(), "shout.js", source).await;
    let tools = wrapped(mods, Tools::new());
    let shout = find(&tools, "Shout");
    assert!(shout.read_only());
    assert_eq!(shout.parameters()["properties"]["v"]["type"], "string");
    let out = shout
        .execute(input(json!({"v": "hi"})).unwrap(), &ctx())
        .await
        .unwrap();
    assert_eq!(out.content, format!("HI@{CWD}"));
}

#[tokio::test]
async fn prompt_submit_rewrites_the_humans_message_and_input_rewrites_reach_the_tool() {
    let source = r#"export default function (haest) {
      haest.on('prompt.submit', text => text + ' (be brief)')
      haest.on('tool.before', call => ({ input: { ...call.input, v: call.input.v + '!' } }))
      haest.on('tool.after', (call, out) => ({ ...out, content: out.content.toUpperCase() }))
    }"#;
    let mods = with_mod(TestUi::new(), "rewrite.js", source).await;
    assert_eq!(mods.rewrite_prompt("fix it").await, "fix it (be brief)");
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Echo")]));
    let out = tools[0]
        .execute(input(json!({"v": "hi"})).unwrap(), &ctx())
        .await;
    assert_eq!(out.unwrap().content, "ECHO:HI!");
}

#[tokio::test]
async fn commands_system_prompt_and_notices_from_a_mod_take_effect() {
    let source = r#"export default function (haest) {
      haest.command('/hello', args => 'say hello to ' + args)
      haest.command('quiet', () => { haest.notice('handled') })
      haest.on('system.prompt', () => 'House rule: ' + haest.workspace)
      haest.on('system.prompt', () => haest.workspace === 'real' && 'Real files here.')
      haest.notice('loaded in ' + haest.cwd)
    }"#;
    let ui = TestUi::new();
    let mods = with_mod(ui.clone(), "house.js", source).await;
    assert_eq!(ui.infos(), [format!("loaded in {CWD}")]);
    assert_eq!(mods.commands(), ["hello", "quiet"]);
    assert_eq!(
        mods.command("/hello", "bob").await,
        CommandOutcome::Prompt("say hello to bob".into())
    );
    assert_eq!(mods.command("quiet", "").await, CommandOutcome::Handled);
    assert_eq!(ui.infos().len(), 2);
    // `cond && 'text'` answers `false`: nothing added, and no failure.
    assert_eq!(mods.system_append().await, "House rule: sandbox");
    assert!(ui.errors().is_empty(), "{:?}", ui.errors());
}

/// A command whose promise never settles never returns; a host that gives
/// up on it (drops the call) finds the mod serving the next one.
#[tokio::test]
async fn a_command_given_up_on_leaves_the_mod_serving() {
    let source = r#"export default function (haest) {
      haest.command('wait', () => new Promise(() => {}))
      haest.command('hello', args => 'hello ' + args)
    }"#;
    let mods = with_mod(TestUi::new(), "wait.js", source).await;
    let waited = tokio::time::timeout(Duration::from_millis(200), mods.command("wait", "")).await;
    assert!(waited.is_err(), "it never settles: {waited:?}");
    let next = tokio::time::timeout(Duration::from_secs(5), mods.command("hello", "bob")).await;
    assert_eq!(next.ok(), Some(CommandOutcome::Prompt("hello bob".into())));
}

#[tokio::test]
async fn a_throwing_mod_is_reported_and_the_host_carries_on() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', () => { throw new Error('boom') })
      haest.on('prompt.submit', () => { throw new Error('bad') })
    }"#;
    let ui = TestUi::new();
    let mods = with_mod(ui.clone(), "thrower.js", source).await;
    assert_eq!(mods.rewrite_prompt("as is").await, "as is");
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    let refused = tools[0]
        .execute(input(json!({"command": "ls"})).unwrap(), &ctx())
        .await;
    assert!(refused.is_err(), "a guard that broke lets nothing through");
    assert!(bash.ran().is_empty());
    let errors = ui.errors();
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().all(|e| e.contains("thrower.js")));
}

#[tokio::test]
async fn a_mod_that_fails_to_load_says_why() {
    use ModLoadError as E;
    type Is = fn(&E) -> bool;
    let haest = env(TestUi::new(), WorkspaceMode::Sandbox);
    let cases: [(&str, &str, Is); 6] = [
        (
            "throws.js",
            "export default function () { throw new Error('nope') }",
            |e| matches!(e, E::Export(_)),
        ),
        ("syntax.ts", "export default function (haest: { {", |e| {
            matches!(e, E::TypeScript(_))
        }),
        ("syntax.js", "export default function (", |e| {
            matches!(e, E::Evaluate(_))
        }),
        ("value.js", "export default 42", |e| {
            matches!(e, E::NotAFunction)
        }),
        (
            "imports.js",
            "import x from './other.js'\nexport default function () {}",
            |e| matches!(e, E::Evaluate(_)),
        ),
        (
            "unknown.js",
            "export default function (haest) { haest.on('tool.during', () => {}) }",
            |e| matches!(e, E::Export(_)),
        ),
    ];
    for (file, source, why) in cases {
        match js(file, source, &haest).await {
            Ok(_) => panic!("{file} must not load"),
            Err(e) => assert!(why(&e) && !e.to_string().is_empty(), "{file}: {e:?}"),
        }
    }
}

#[tokio::test]
async fn a_default_export_that_never_returns_is_stopped_at_the_hosts_load_timeout() {
    let haest = env(TestUi::new(), WorkspaceMode::Sandbox);
    let wait = Duration::from_millis(200);
    let caps = test_caps().with_timeout(wait);
    let hangs = "export default () => new Promise(() => {})";
    let loaded = JsMod::load_with(Path::new("hangs.js"), hangs.into(), &haest, caps).await;
    assert!(matches!(loaded, Err(ModLoadError::Timeout(t)) if t == wait));
}

#[tokio::test]
async fn a_mod_asks_the_human_and_their_answer_decides() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', async (call, ctx) => {
        const verdict = await haest.ask({ toolName: call.name, description: 'run it?', inputPreview: String(call.input.command) }, ctx.signal)
        return verdict === 'allow' ? undefined : { deny: 'the human said no' }
      })
    }"#;
    let ui = TestUi::answering([ApprovalDecision::Deny, ApprovalDecision::Allow]);
    let mods = with_mod(ui.clone(), "asker.js", source).await;
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    let call = || input(json!({"command": "make"})).unwrap();
    assert!(tools[0].execute(call(), &ctx()).await.is_err());
    tools[0].execute(call(), &ctx()).await.unwrap();
    assert_eq!(bash.ran().len(), 1);
    let asks = ui.asks();
    assert_eq!(asks.len(), 2);
    assert_eq!(
        (asks[0].tool_name.as_str(), asks[0].input_preview.as_str()),
        ("Bash", "make")
    );
}

/// An ask under a subagent's call's `ctx.signal` names that subagent
/// (`ctx.subagent`), since another agent's call may have the call's id;
/// one that names a subagent keeps it, and the conversation's own call
/// names none.
#[tokio::test]
async fn an_ask_under_ctx_signal_names_the_calls_subagent() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', async (call, ctx) => {
        const req = { toolName: 'Bash', description: 'd', inputPreview: ctx.subagent ?? 'main', toolUseId: ctx.toolCallId }
        if (call.input.own) req.subagent = 'own'
        await haest.ask(req, ctx.signal)
      })
    }"#;
    let ui = TestUi::answering([ApprovalDecision::Allow; 3]);
    let mods = with_mod(ui.clone(), "subagent.js", source).await;
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Bash")]));
    let sub = ctx().with_tool_call_id("call_0").with_subagent("sub-1");
    let main = ctx().with_tool_call_id("call_0");
    let runs = [
        (json!({}), &sub),
        (json!({"own": true}), &sub),
        (json!({}), &main),
    ];
    for (args, at) in runs {
        tools[0].execute(input(args).unwrap(), at).await.unwrap();
    }
    let named: Vec<_> = ui
        .asks()
        .into_iter()
        .map(|a| (a.input_preview, a.subagent))
        .collect();
    let sub = (String::from("sub-1"), Some(String::from("sub-1")));
    let own = (String::from("sub-1"), Some(String::from("own")));
    assert_eq!(named, [sub, own, (String::from("main"), None)]);
}

/// An ask's subagent and call come from its signal alone: with no signal
/// (or one that is not an object) nothing a mod put on `Object.prototype`
/// reads as one. Here a `subagent` only an empty object sees.
#[tokio::test]
async fn an_ask_without_a_signal_reads_nothing_off_the_prototype() {
    let source = r#"export default function (haest) {
      Object.defineProperty(Object.prototype, 'subagent', {
        get() { return Object.keys(this).length === 0 ? 'polluted' : undefined },
        set(v) { Object.defineProperty(this, 'subagent', { value: v, enumerable: true, writable: true }) },
        configurable: true,
      })
      haest.on('tool.before', async () => {
        await haest.ask({ toolName: 'Bash', description: 'd', inputPreview: 'p' }, 'no signal')
      })
    }"#;
    let ui = TestUi::answering([ApprovalDecision::Allow]);
    let mods = with_mod(ui.clone(), "prototype.js", source).await;
    let tools = wrapped(mods, Tools::from_iter([Probe::new("Bash")]));
    tools[0]
        .execute(input(json!({})).unwrap(), &ctx())
        .await
        .unwrap();
    let asked: Vec<_> = ui.asks().into_iter().map(|a| a.subagent).collect();
    assert_eq!(asked, [None]);
}

#[tokio::test]
async fn an_ask_under_ctx_signal_ends_when_the_call_is_interrupted() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', async (call, ctx) =>
        (await haest.ask({ toolName: 'Bash', description: 'd', inputPreview: 'p' }, ctx.signal)) === 'allow'
          ? undefined : { deny: 'no' })
    }"#;
    let ui = TestUi::holding();
    let mods = with_mod(ui.clone(), "held.js", source).await;
    let bash = Probe::new("Bash");
    let tools = wrapped(mods, Tools::from_iter([bash.clone()]));
    let c = ctx();
    let cancel = c.cancel().clone();
    let (out, ()) = tokio::join!(tools[0].execute(input(json!({})).unwrap(), &c), async {
        while ui.asks().is_empty() {
            tokio::task::yield_now().await;
        }
        cancel.cancel();
    });
    assert!(out.is_err());
    assert!(bash.ran().is_empty());
    assert!(ui.errors().is_empty(), "an interrupt is not a mod failure");
}

/// A call whose token already fired is interrupted before it is sent: the
/// mod's handler never runs.
#[tokio::test]
async fn a_call_already_interrupted_never_reaches_the_mod() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', () => { haest.notice('asked') })
      haest.on('prompt.submit', () => undefined)
    }"#;
    let ui = TestUi::new();
    let haest = env(ui.clone(), WorkspaceMode::Sandbox);
    let m = js("late.js", source, &haest).await.expect("the mod loads");
    let c = ctx();
    c.cancel().cancel();
    let call = ModToolCall {
        name: "Echo".into(),
        input: input(json!({})).unwrap(),
        read_only: true,
    };
    assert!(m.tool_before(&call, &c, &haest).await.is_err());
    // The mod's thread takes requests in order: once this one is answered,
    // one sent before it has run.
    m.prompt_submit("flush", &haest).await.unwrap();
    assert!(ui.infos().is_empty(), "{:?}", ui.infos());
}

#[tokio::test]
async fn a_runaway_mod_is_stopped_and_its_next_call_still_works() {
    let source = r#"export default function (haest) {
      haest.on('tool.before', call => { if (call.input.v === 'loop') for (;;) {} })
    }"#;
    let ui = TestUi::new();
    let mods = with_mod(ui.clone(), "spin.js", source).await;
    let echo = Probe::new("Echo");
    let tools = wrapped(mods, Tools::from_iter([echo.clone()]));
    assert!(
        tools[0]
            .execute(input(json!({"v": "loop"})).unwrap(), &ctx())
            .await
            .is_err()
    );
    let out = tools[0]
        .execute(input(json!({"v": "ok"})).unwrap(), &ctx())
        .await;
    assert_eq!(out.unwrap().content, "echo:ok");
    assert_eq!(ui.errors().len(), 1);
}

/// Dropping a mod stops its code at once, even mid-loop: its thread ends,
/// letting go of the host's ui, long before the loop's slice is up.
#[tokio::test]
async fn a_dropped_mod_stops_its_code_mid_loop() {
    let source = r#"export default function (haest) {
      haest.on('prompt.submit', text => { if (text === 'spin') for (;;) {} return text })
    }"#;
    let ui = TestUi::new();
    let held = Arc::downgrade(&ui);
    let haest = env(ui, WorkspaceMode::Sandbox);
    let caps = VmCaps::mod_file().with_slice(Duration::from_secs(60));
    let m = JsMod::load_with(Path::new("spin.js"), source.into(), &haest, caps)
        .await
        .expect("the mod loads");
    let spin = m.prompt_submit("spin", &haest);
    let given_up = tokio::time::timeout(Duration::from_millis(200), spin).await;
    assert!(given_up.is_err(), "the loop is running");
    drop((m, haest));
    let dropped = Instant::now();
    while held.strong_count() > 0 {
        let took = dropped.elapsed();
        assert!(
            took < Duration::from_secs(10),
            "still running {took:?} after the drop"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
