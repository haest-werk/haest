//! The `anvil` setting in a built conversation: the ANVIL mod loads right
//! after the built-ins, main's system prompt teaches the kinds named, and a
//! turn that carries a stamp reaches the model framed.

use haest_core::fs::MemFs;
use haest_settings::{AnvilKinds, Settings};

use super::{hardcoded, openrouter_key};
use crate::{
    BuildOptions, RuntimeInputs, World, build,
    testkit::{Deny, Recorded},
};

#[tokio::test]
async fn the_anvil_setting_loads_the_mod_after_the_built_ins_and_before_the_mod_files() {
    let files = MemFs::from_files([(
        "/h/.config/haest/mods/mine.js",
        "export default (haest) => haest.on('prompt.submit', t => t + ' (mine)')",
    )]);
    let settings = Settings {
        anvil: AnvilKinds {
            choice: true,
            ..AnvilKinds::NONE
        },
        mods: true,
        ..hardcoded()
    };
    let inputs = RuntimeInputs::new(settings, World::files(files)).with_keys(openrouter_key());
    let rt = build(inputs, Recorded::default(), Deny, BuildOptions::default())
        .await
        .unwrap();
    assert_eq!(
        rt.mods().names(),
        ["approval", "plan", "anvil", "mod files"]
    );

    let prompt = rt.agent().deps().system_prompt().system_prompt().await;
    assert!(prompt.contains("```anvil\n@choice "), "{prompt}");
    assert!(!prompt.contains("```anvil\n@input "), "{prompt}");

    // Framed first, then the mod file adds its tag after the fence.
    let stamp =
        r#"<stamp block="target" kind="choice" value="staging" label="Staging">Staging.</stamp>"#;
    let turn = rt.mods().rewrite_prompt(stamp).await;
    assert!(turn.contains(&format!("\n{stamp}\n")), "{turn}");
    assert!(
        turn.ends_with(" (mine)") && !turn.starts_with(stamp),
        "{turn}"
    );
}
