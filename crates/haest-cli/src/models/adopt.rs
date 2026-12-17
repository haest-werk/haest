//! `haest models aliases --adopt`: the aliases haest proposes
//! (`aliases.json` at `catalog_url`) checked, then written into the user's
//! config.toml as `{ family, tier }`, every other line kept. haest has no
//! aliases of its own: this is how a user takes the proposed ones.

use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, bail};
use haest::{
    config::Loaded,
    core::fs::Fs,
    providers::{ModelAliases, ModelSelector},
    runtime::AliasFile,
    workspace::RealFs,
};

use super::{Mode, fetch};

/// Whether an alias the user already has is replaced by the proposed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Overwrite {
    Keep,
    Replace,
}

impl Overwrite {
    pub(super) fn of(overwrite: bool) -> Self {
        if overwrite { Self::Replace } else { Self::Keep }
    }
}

/// What an adoption wrote, or would write: each proposed alias by name.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Adopted {
    added: Vec<String>,
    replaced: Vec<String>,
    /// The user's own, kept: `--overwrite` replaces them.
    kept: Vec<String>,
}

/// Downloads `aliases.json` and adopts it into the config.toml this load
/// read (or would have).
pub(super) async fn run(
    loaded: &Loaded,
    overwrite: Overwrite,
    mode: Mode,
) -> anyhow::Result<String> {
    let Some(path) = loaded.resolved.user_file.clone() else {
        bail!("this haest reads no config.toml of yours to write the aliases into");
    };
    let text = fetch::file(&loaded.config.catalog_url, "aliases.json").await?;
    let adopted = adopt(&RealFs, &path, &text, overwrite, mode).await?;
    Ok(adopted.shown(&path, mode))
}

/// `proposal` (an aliases.json's text) checked whole, then each alias set
/// in `[model_aliases]` of the config.toml at `path` (one the file has
/// kept, unless `overwrite`), and the file written unless `mode` is a dry
/// run. A proposal with one bad alias writes nothing.
pub(super) async fn adopt(
    fs: &dyn Fs,
    path: &Path,
    proposal: &str,
    overwrite: Overwrite,
    mode: Mode,
) -> anyhow::Result<Adopted> {
    let proposed: BTreeMap<String, ModelSelector> = serde_json::from_str(proposal)
        .context("the downloaded aliases.json is not haest's alias proposal; nothing written")?;
    // Each checked as the loader will read it back, before a line is written.
    let check = ModelAliases::new();
    for (name, selector) in &proposed {
        check
            .set_selector_alias(name, selector.clone())
            .context("the downloaded aliases.json has an alias haest refuses; nothing written")?;
    }
    let mut file = AliasFile::read(fs, path)
        .await
        .with_context(|| format!("{} cannot take the aliases", path.display()))?;
    let mut adopted = Adopted::default();
    for (name, selector) in &proposed {
        let had = file.contains(name);
        if had && overwrite == Overwrite::Keep {
            adopted.kept.push(name.clone());
            continue;
        }
        file.set_selector(name, selector);
        let list = if had {
            &mut adopted.replaced
        } else {
            &mut adopted.added
        };
        list.push(name.clone());
    }
    let changed = !(adopted.added.is_empty() && adopted.replaced.is_empty());
    if mode == Mode::Write && changed {
        file.write(fs, path)
            .await
            .with_context(|| format!("{} cannot take the aliases", path.display()))?;
    }
    Ok(adopted)
}

impl Adopted {
    fn shown(&self, path: &Path, mode: Mode) -> String {
        let names = |n: &[String]| n.join(", ");
        let mut out = String::new();
        let lines = [
            ("Added", &self.added),
            ("Replaced", &self.replaced),
            ("Kept yours (--overwrite replaces them)", &self.kept),
        ];
        for (what, list) in lines.into_iter().filter(|(_, l)| !l.is_empty()) {
            out.push_str(&format!("{what}: {}\n", names(list)));
        }
        let written = match mode {
            Mode::DryRun => "Nothing written (--dry-run).".to_string(),
            Mode::Write if self.added.is_empty() && self.replaced.is_empty() => {
                format!("{} is as it was.", path.display())
            }
            Mode::Write => format!("Written to {}.", path.display()),
        };
        out.push_str(&written);
        out
    }
}

#[cfg(test)]
mod tests;
