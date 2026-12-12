//! The `anvil` setting in a built conversation: the ANVIL mod loads right
//! after the built-ins, main's system prompt and a subagent's carry the
//! section for the kinds named, and a turn that carries a stamp reaches the
//! model framed. What the section and the framing say is the mod's own
//! test; here each is the one a lone [`AnvilMod`] gives.

use haest_core::{
    LoopEvent,
    fs::MemFs,
    testing::{ScriptedProvider, text_answer, tool_answer},
};
use haest_mods::{AnvilMod, Mods};
use haest_settings::{AnvilKinds, Settings};
use serde_json::json;

use super::{hardcoded, openrouter_key};
use crate::{
    BuildOptions, Runtime, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

fn choice() -> AnvilKinds {
    AnvilKinds::from_words(["choice"]).unwrap()
}

async fn built(inputs: RuntimeInputs) -> Runtime<Recorded> {
    build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap()
}

/// What a lone [`AnvilMod`] for `kinds` adds to the system prompt and makes
/// of `turn`, in `rt`'s environment.
async fn alone(rt: &Runtime<Recorded>, kinds: AnvilKinds, turn: &str) -> (String, String) {
    let mods = Mods::new(rt.mods().env().clone(), [AnvilMod::new(kinds)]);
    (mods.system_append().await, mods.rewrite_prompt(turn).await)
}

#[tokio::test]
async fn the_anvil_setting_loads_the_mod_after_the_built_ins_and_before_the_mod_files() {
    let files = MemFs::from_files([(
        "/h/.config/haest/mods/mine.js",
        "export default (haest) => haest.on('prompt.submit', t => t + ' (mine)')",
    )]);
    let settings = Settings {
        anvil: choice(),
        mods: true,
        ..hardcoded()
    };
    let rt =
        built(RuntimeInputs::new(settings, World::files(files)).with_keys(openrouter_key())).await;
    assert_eq!(
        rt.mods().names(),
        ["approval", "plan", "anvil", "mod files"]
    );

    let stamp =
        r#"<stamp block="target" kind="choice" value="staging" label="Staging">Staging.</stamp>"#;
    let (section, framed) = alone(&rt, choice(), stamp).await;
    let prompt = rt.agent().deps().system_prompt().system_prompt().await;
    assert!(!section.is_empty() && prompt.contains(&section), "{prompt}");
    let (every_kind, _) = alone(&rt, AnvilKinds::ALL, stamp).await;
    assert!(!prompt.contains(&every_kind), "only the kinds named");

    // Framed first, then the mod file adds its tag after the fence.
    assert_ne!(framed, stamp);
    let turn = rt.mods().rewrite_prompt(stamp).await;
    assert_eq!(turn, format!("{framed} (mine)"));
}

/// A subagent asks the human nothing itself, but it reads the same section
/// main does: its system prompt is main's with the mods' additions.
#[tokio::test]
async fn a_subagents_system_prompt_carries_the_section_too() {
    let spawn = json!({"description": "scout", "prompt": "find it", "run_in_background": false});
    let model = ScriptedProvider::new([
        tool_answer(&[("call-1", "Agent", spawn)]),
        text_answer("found it"),
        text_answer("done"),
    ]);
    let settings = Settings {
        anvil: choice(),
        agents: true,
        ..hardcoded()
    };
    let inputs = RuntimeInputs::new(settings, World::files(MemFs::new()))
        .with_providers(crate::testkit::unnudged())
        .with_models(model.resolver());
    let mut rt = built(inputs).await;
    let outcome = rt.human_turn("go", &mut |_: LoopEvent| {}).await;
    assert_eq!(outcome.error, None, "{outcome:?}");

    let (section, _) = alone(&rt, choice(), "").await;
    let requests = model.requests();
    let main = &requests[0].system;
    let sub = (requests.iter())
        .find(|r| r.system != *main)
        .expect("the subagent asked the model");
    assert!(main.contains(&section), "{main}");
    assert!(sub.system.contains(&section), "{}", sub.system);
}
