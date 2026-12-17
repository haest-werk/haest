//! What a conversation offers, as a peer asks it: the tools the model sees,
//! the mods' commands, the skills found, each MCP server, connected or
//! failed with its reason, the ANVIL kinds its human is asked with, and
//! the model aliases with what each runs on now.

use std::sync::{Arc, Mutex};

use haest_core::{fs::MemFs, skills::SkillSources};
use haest_mcp::{McpServerConfig, McpTransport};
use haest_providers::{ModelAliases, ProviderRegistry};
use haest_session::{Hub, start};
use haest_settings::{AnvilKinds, Settings};
use haest_wire::McpState;
use rmcp::ServiceExt;

use super::{
    Gateway, hardcoded,
    model_alias::{self, Model, built_from, serving, settings},
    session::{Echo, built},
};
use crate::{Runtime, Ui};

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
    let unplaced = models.peek_model_spec("both", None);
    assert_eq!(unplaced.as_deref(), Some("alpha:m"));
    for alias in &offered.aliases {
        let switched = rt.set_model_spec(&alias.name).ok();
        assert_eq!(alias.spec, switched, "{alias:?}");
        rt.set_model_spec(main).unwrap();
    }
    rt.shut_down().await;
}

/// Answering an inventory builds no provider and asks for no key, with
/// subagents on (the Agent tool, listed in it, names the aliases a subagent
/// can run on), and after `/alias` and `/unalias` change the aliases: a peer
/// asks after every turn, and a key command may wait half a minute for a
/// touch. A provider found without its key is passed over as `/model`
/// passes it over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_inventory_builds_no_provider_and_asks_for_no_key() {
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let keys = {
        let asked = asked.clone();
        move |name: &str| {
            asked.lock().unwrap().push(name.to_owned());
            (name == "OPENROUTER_API_KEY").then(|| "sk-or".to_owned())
        }
    };
    let aliases = ModelAliases::new();
    let fallback = ["anthropic:m", "openrouter:v/m"];
    aliases.set_alias("fallback", fallback).unwrap();
    let main = "beta:main";
    let registry = serving(ProviderRegistry::new(keys), &Model::new("haiku"), &["beta"]);
    let s = settings(main, None);
    assert!(s.agents, "the Agent tool is listed");
    let rt = built_from(Arc::new(MemFs::new()), s, registry, aliases)
        .await
        .unwrap();
    let asks = || asked.lock().unwrap().len();

    let before = asks();
    assert_eq!(spec(&rt, "fallback").as_deref(), Some("openrouter:v/m"));
    no_key_asked(&asked, before);

    crate::alias::alias(&rt, "x openrouter:v/m").await;
    let before = asks();
    assert_eq!(spec(&rt, "x").as_deref(), Some("openrouter:v/m"));
    no_key_asked(&asked, before);

    crate::alias::unalias(&rt, "x").await;
    let before = asks();
    assert!(
        crate::inventory::of(&rt)
            .aliases
            .iter()
            .all(|a| a.name != "x")
    );
    no_key_asked(&asked, before);
    rt.shut_down().await;
}

/// No key asked of the key source since it had been asked `before` times.
#[track_caller]
fn no_key_asked(asked: &Mutex<Vec<String>>, before: usize) {
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), before, "{asked:?}");
}

/// The spec the inventory lists for the alias `name`.
fn spec<U: Ui>(rt: &Runtime<U>, name: &str) -> Option<String> {
    let offered = crate::inventory::of(rt);
    let entry = offered.aliases.into_iter().find(|a| a.name == name);
    entry.unwrap().spec
}
