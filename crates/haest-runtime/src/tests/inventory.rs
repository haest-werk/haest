//! What a conversation offers, as a peer asks it: the tools the model sees,
//! the mods' commands, the skills found, each MCP server, connected or
//! failed with its reason, the ANVIL kinds its human is asked with, and
//! the model aliases with what each runs on now.

use std::sync::Arc;

use haest_core::{fs::MemFs, skills::SkillSources};
use haest_mcp::{McpServerConfig, McpTransport};
use haest_providers::ModelAliases;
use haest_session::{Hub, start};
use haest_settings::{AnvilKinds, Settings};
use haest_wire::McpState;
use rmcp::ServiceExt;

use super::{
    Gateway, hardcoded,
    model_alias::{self, Model, settings},
    session::{Echo, built},
};

#[tokio::test]
async fn the_inventory_lists_what_the_conversation_offers() {
    let fs = Arc::new(MemFs::from_files([(
        "/h/.claude/skills/review/SKILL.md",
        "---\nname: review\ndescription: reviews a change\n---\n\nReview it.\n",
    )]));
    let settings = Settings {
        mods: true,
        skills: SkillSources::ALL,
        anvil: AnvilKinds::from_words(["input", "choice"]).unwrap(),
        ..hardcoded()
    };
    let hub = Hub::new("s1");
    let rt = built(&fs, settings, Gateway::default(), &hub).await;
    let (client, server) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        if let Ok(running) = Echo.serve(server).await {
            let _ = running.waiting().await;
        }
    });
    rt.mcp()
        .connect_transport("echo", client, &Default::default())
        .await;
    let broken = McpServerConfig::new("broken", McpTransport::stdio("/no/such/program"));
    rt.mcp().connect(&[broken]).await;
    let session = start(rt, hub);

    let offered = session.inventory().await.unwrap();
    session.close().await;

    assert_eq!(offered.version, env!("CARGO_PKG_VERSION"));
    assert!(
        offered.tools.contains(&"Read".to_string()),
        "{:?}",
        offered.tools
    );
    let own: Vec<String> = (crate::BUILTIN_COMMANDS.iter())
        .map(|c| c.name.to_string())
        .collect();
    assert!(
        offered.commands.starts_with(&own),
        "haest's own first: {:?}",
        offered.commands
    );
    assert!(
        offered.commands.contains(&"plan".to_string()),
        "then the mods': {:?}",
        offered.commands
    );
    assert_eq!(offered.skills, ["review"]);
    assert_eq!(offered.anvil, ["choice", "input"]);
    let servers: Vec<_> = (offered.mcp_servers.iter())
        .map(|s| (s.name.as_str(), s.status, s.error.is_some()))
        .collect();
    assert_eq!(
        servers,
        [
            ("echo", McpState::Connected, false),
            ("broken", McpState::Failed, true),
        ]
    );
}

/// Every alias, haest's and the user's, by name, with the spec
/// `/model <alias>` switches to now: on the provider main is on where that
/// one serves it, and none where nothing here does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_inventory_lists_each_alias_with_what_model_would_switch_to() {
    let aliases = ModelAliases::new();
    aliases.set_alias("both", ["alpha:m", "beta:m"]).unwrap();
    aliases.set_alias("nowhere", ["gamma:m"]).unwrap();
    let main = "beta:main";
    let model = Model::new("haiku");
    let providers = ["alpha", "beta"];
    let mut rt = model_alias::built(settings(main, None), &model, &providers, aliases)
        .await
        .unwrap();

    let offered = crate::inventory::of(&rt);

    let names: Vec<_> = (rt.model_aliases().aliases().iter())
        .map(|a| a.name().to_string())
        .collect();
    let listed: Vec<_> = offered.aliases.iter().map(|a| a.name.clone()).collect();
    assert_eq!(listed, names, "every alias, by name");
    let entry = |name: &str| offered.aliases.iter().find(|a| a.name == name).unwrap();
    let (both, nowhere) = (entry("both"), entry("nowhere"));
    assert_eq!(both.spec.as_deref(), Some("beta:m"), "main's provider");
    assert!(both.user && nowhere.user);
    assert_eq!(nowhere.spec, None, "no provider here serves it");
    assert!(offered.aliases.iter().any(|a| !a.user), "haest's own too");
    // On no provider yet, the user's own order would have it on alpha.
    let models = rt.agent().deps().shared().models();
    let unplaced = models.peek_model_spec_for("both", None).unwrap();
    assert_eq!(unplaced.as_deref(), Some("alpha:m"));
    for alias in &offered.aliases {
        let switched = rt.set_model_spec(&alias.name).ok();
        assert_eq!(alias.spec, switched, "{alias:?}");
        rt.set_model_spec(main).unwrap();
    }
    rt.shut_down().await;
}
