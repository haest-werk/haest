use haest::providers::{ModelAliases, ModelSelector};

use super::*;

#[test]
fn the_list_names_every_model_and_marks_the_default() {
    let catalog = Catalog::builtin();
    let text = render(catalog);
    assert!(catalog.models().all(|m| text.contains(&m.spec)));
    let default_line = text.lines().find(|l| l.contains("(default)")).unwrap();
    assert!(default_line.contains(catalog.default_model()));
    assert_eq!(window(1_000_000), "1M");
    assert_eq!(window(200_000), "200K");
}

/// Every alias has its line with what it runs on now, or why not.
#[test]
fn every_alias_shows_what_it_runs_on_now_or_why_not() {
    let aliases = ModelAliases::new();
    aliases
        .set_alias("fast", ["anthropic:claude-haiku-5-5"])
        .unwrap();
    let haiku = ModelSelector::new("anthropic").with_tier("haiku");
    aliases.set_selector_alias("haiku", haiku).unwrap();
    let registry =
        ProviderRegistry::new(|name: &str| (name == "OPENROUTER_API_KEY").then(|| "k".to_string()))
            .with_aliases(aliases.clone());
    let resolved = aliases.resolved(&registry, None);
    let text = render_aliases(&resolved);
    let line = |name: &str| {
        let found = text
            .lines()
            .find(|l| l.split_whitespace().next() == Some(name));
        found
            .unwrap_or_else(|| panic!("no {name} in {text}"))
            .to_string()
    };
    assert!(line("haiku").contains("openrouter:anthropic/claude-haiku-5.5"));
    assert!(line("fast").contains("ANTHROPIC_API_KEY"));
    assert!(aliases.aliases().iter().all(|a| text.contains(a.name())));
}

/// With no alias, the list says how to get them: the adopt command.
#[test]
fn no_aliases_names_the_command_that_adopts_them() {
    let aliases = ModelAliases::new();
    let registry = ProviderRegistry::new(|_: &str| None);
    let text = render_aliases(&aliases.resolved(&registry, None));
    assert!(text.contains("haest models aliases --adopt"), "{text}");
}
