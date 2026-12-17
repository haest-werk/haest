//! `haest models`: the catalog haest runs on, grouped, with each model's
//! window and price, then the model aliases and what each runs on now.
//! `haest models aliases`: only those; `--adopt` writes the ones haest
//! proposes (adopt.rs). `haest models update`: a newer catalog (update.rs).

mod adopt;
mod fetch;
mod update;

use std::process::ExitCode;

use clap::Subcommand;
use haest::{
    config::Loaded,
    core::catalog::ModelInfo,
    providers::{Catalog, ProviderRegistry, ResolvedAliases},
};

/// `haest models update` and `haest models aliases`. Each downloads only
/// when asked to (`update`, `aliases --adopt`): nothing fetches on its own.
#[derive(Debug, Subcommand)]
pub(crate) enum ModelsAction {
    /// Download a newer model catalog (models.json at catalog_url), show what it changes against the one in use, and write it for every haest from its next start.
    Update {
        /// Show what the download changes; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Write the download even when it is older than the catalog downloaded before (a mirror that lags).
        #[arg(long)]
        force: bool,
    },
    /// List your model aliases and what each runs on now; --adopt writes the ones haest proposes into your config.toml.
    Aliases {
        /// Download the aliases haest proposes (aliases.json at catalog_url) and write each into the model_aliases table of your config.toml as { family, tier }, every other line kept. One you already have, in any case, is kept and listed.
        #[arg(long)]
        adopt: bool,
        /// With --adopt: replace an alias you already have by the proposed one.
        #[arg(long, requires = "adopt")]
        overwrite: bool,
        /// With --adopt: show what it would write; write nothing.
        #[arg(long, requires = "adopt")]
        dry_run: bool,
    },
}

/// Whether a command that may write writes, or only shows what it would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Write,
    DryRun,
}

impl Mode {
    fn of(dry_run: bool) -> Self {
        if dry_run { Self::DryRun } else { Self::Write }
    }
}

/// `haest models [update | aliases]`: what it prints, or why it failed.
pub(crate) async fn run(action: Option<ModelsAction>, loaded: &Loaded) -> anyhow::Result<String> {
    match action {
        None => {
            let aliases = render_aliases(&resolved(loaded));
            Ok(format!("{}\n{aliases}", render(Catalog::builtin())))
        }
        Some(ModelsAction::Aliases { adopt: false, .. }) => Ok(render_aliases(&resolved(loaded))),
        Some(ModelsAction::Aliases {
            adopt: true,
            overwrite,
            dry_run,
        }) => {
            let overwrite = adopt::Overwrite::of(overwrite);
            adopt::run(loaded, overwrite, Mode::of(dry_run)).await
        }
        Some(ModelsAction::Update { dry_run, force }) => {
            update::run(loaded, update::Older::of(force), Mode::of(dry_run)).await
        }
    }
}

/// The exit of a `haest models` run that printed or failed.
pub(crate) fn exit(done: anyhow::Result<String>) -> ExitCode {
    match done {
        Ok(text) => {
            crate::say::outln!("{}", crate::render::inert(text.trim_end_matches('\n')));
            ExitCode::SUCCESS
        }
        Err(e) => crate::fail(1, format!("{e:#}")),
    }
}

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

/// The catalog's models, group by group, under which catalog it is.
pub(crate) fn render(catalog: &Catalog) -> String {
    let mut out = match catalog.revision() {
        Some(revision) => format!(
            "Model catalog: {} revision {revision}\n\n",
            Catalog::builtin_source()
        ),
        None => String::new(),
    };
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
        "\nAny provider:model works, these are the ones haest knows the window and price of. haest models update downloads a newer catalog.\n",
    );
    out
}

/// Every alias the loaded settings give, resolved as a conversation starting
/// now would: over the loaded keys, providers.json and `provider_order`.
pub(crate) fn resolved(loaded: &Loaded) -> ResolvedAliases {
    let registry = ProviderRegistry::new(loaded.keys.clone())
        .with_custom(loaded.providers.clone())
        .with_aliases(loaded.aliases.clone());
    loaded.aliases.resolved(&registry, None)
}

/// The aliases, one a line: its name, the spec it runs on now; one nothing
/// here can serve says why. None: how to get them.
pub(crate) fn render_aliases(aliases: &ResolvedAliases) -> String {
    if aliases.iter().next().is_none() {
        return "No model aliases: haest has none of its own. haest models aliases --adopt writes the ones it proposes into your config.toml; [model_aliases] or /alias sets your own. A model id without its provider (glm-5.4) works without one.\n".into();
    }
    format!(
        "Aliases (-m, /model, a subagent's model), and what each runs on now\n{aliases}\nA model id without its provider (glm-5.4) works too. Set your own with [model_aliases] or /alias; provider_order says which provider goes first.\n"
    )
}

#[cfg(test)]
mod tests;
