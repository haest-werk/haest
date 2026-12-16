//! `haest models`: the catalog, grouped, with each model's window and price,
//! then the model aliases and what each runs on now. `--aliases`: only those.

use haest::{
    config::Loaded,
    core::{ModelError, ModelResolver, catalog::ModelInfo, error::report},
    providers::{Alias, Catalog, ProviderRegistry},
};

fn window(tokens: u64) -> String {
    if tokens >= 1_000_000 && tokens % 1_000_000 == 0 {
        format!("{}M", tokens / 1_000_000)
    } else {
        format!("{}K", tokens / 1000)
    }
}

/// `$3 / $15` per million tokens in / out, or `-` for an unpriced model.
fn price(m: &ModelInfo) -> String {
    m.pricing
        .as_ref()
        .map_or("-".into(), |p| format!("${} / ${}", p.input, p.output))
}

/// The catalog's models, group by group.
pub(crate) fn render(catalog: &Catalog) -> String {
    let mut out = String::new();
    for group in catalog.groups() {
        out.push_str(&format!("{}\n", group.label));
        for m in &group.models {
            let default = if m.spec == catalog.default_model() {
                "  (default)"
            } else {
                ""
            };
            out.push_str(&format!(
                "  {:<52} {:>5}  {}{default}\n",
                m.spec,
                window(m.context_window),
                price(m)
            ));
        }
    }
    out.push_str(
        "\nAny provider:model works, these are the ones haest knows the window and price of.\n",
    );
    out
}

/// Each alias, and the spec it stands for now (or why none can be used).
pub(crate) type Resolved = Vec<(Alias, Result<String, ModelError>)>;

/// Every alias the loaded settings give, resolved as a conversation starting
/// now would: over the loaded keys, providers.json and `provider_order`.
pub(crate) fn resolved(loaded: &Loaded) -> Resolved {
    let registry = ProviderRegistry::new(loaded.keys.clone())
        .with_custom(loaded.providers.clone())
        .with_aliases(loaded.aliases.clone());
    let aliases = loaded.aliases.aliases();
    aliases
        .into_iter()
        .map(|a| {
            let now = registry.model_spec_for(a.name(), None);
            (a, now)
        })
        .collect()
}

/// The aliases, one a line: its name, the spec it runs on now, `yours` for
/// one the user set; one nothing here can serve says why.
pub(crate) fn render_aliases(aliases: &Resolved) -> String {
    let width = aliases
        .iter()
        .map(|(a, _)| a.name().len())
        .max()
        .unwrap_or(0);
    let mut out =
        String::from("Aliases (-m, /model, a subagent's model), and what each runs on now\n");
    for (alias, now) in aliases {
        let yours = if alias.is_user() { "  (yours)" } else { "" };
        let now = match now {
            Ok(spec) => spec.clone(),
            Err(e) => format!("- {}", report(e)),
        };
        out.push_str(&format!("  {:<width$}  {now}{yours}\n", alias.name()));
    }
    out.push_str(
        "\nA model id without its provider (glm-5.4) works too. Set your own with [model_aliases] or /alias; provider_order says which provider goes first.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use haest::providers::ModelAliases;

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

    /// Every alias has its line with what it runs on now, or why not, and
    /// the user's own is marked.
    #[test]
    fn every_alias_shows_what_it_runs_on_now_or_why_not() {
        let aliases = ModelAliases::new();
        aliases
            .set_alias("fast", ["anthropic:claude-haiku-5-5"])
            .unwrap();
        let registry = ProviderRegistry::new(|name: &str| {
            (name == "OPENROUTER_API_KEY").then(|| "k".to_string())
        })
        .with_aliases(aliases.clone());
        let resolved: Resolved = (aliases.aliases().into_iter())
            .map(|a| {
                let now = registry.model_spec_for(a.name(), None);
                (a, now)
            })
            .collect();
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
        let fast = line("fast");
        assert!(
            fast.contains("ANTHROPIC_API_KEY") && fast.contains("(yours)"),
            "{fast}"
        );
        assert!(aliases.aliases().iter().all(|a| text.contains(a.name())));
    }
}
