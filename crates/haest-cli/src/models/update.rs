//! `haest models update`: a newer model catalog downloaded from
//! `catalog_url`, checked before anything is written, shown against the
//! catalog in use, and written to `<config_dir>/catalog/models.json`,
//! which every haest installs from its next start while it is newer than
//! the catalog it was built with.

use std::path::Path;

use anyhow::Context;
use haest::{
    config::Loaded,
    core::{
        error::report,
        fs::{Fs, read_text_if_present},
    },
    providers::{__private::CatalogChanges, Catalog, ModelAliases, PublishedCatalogError},
    workspace::RealFs,
};

use super::{Mode, fetch};

/// Whether a download older than the catalog already downloaded is written
/// all the same (`--force`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Older {
    Refuse,
    Write,
}

impl Older {
    pub(super) fn of(force: bool) -> Self {
        if force { Self::Write } else { Self::Refuse }
    }
}

/// Downloads `models.json` and updates the file this load reads it from.
pub(super) async fn run(loaded: &Loaded, older: Older, mode: Mode) -> anyhow::Result<String> {
    let text = fetch::file(&loaded.config.catalog_url, "models.json").await?;
    let path = loaded.config.catalog_file();
    update(&RealFs, &path, &text, &loaded.aliases, older, mode).await
}

/// `downloaded` (a models.json's text) checked, its changes against the
/// catalog in use shown, and written to `path` unless `mode` is a dry run,
/// it is no newer than the bundled catalog, or it is no newer than the one
/// at `path` and `older` refuses. A download that is not a catalog haest
/// takes writes nothing.
///
/// The catalog in use is the one at `path` when it takes the bundled one's
/// place (what the next start installs), else the bundled one. This command
/// loads without it, so a broken file never stops the command that mends
/// it; why it is broken is shown.
pub(super) async fn update(
    fs: &dyn Fs,
    path: &Path,
    downloaded: &str,
    aliases: &ModelAliases,
    older: Older,
    mode: Mode,
) -> anyhow::Result<String> {
    let new = Catalog::from_published_if_newer(downloaded)
        .context("the downloaded models.json is not a catalog haest takes; nothing written")?;
    let Some(new) = new else {
        return Ok(format!(
            "This haest is already at catalog revision {}; the download is no newer. Nothing written.",
            shown(Catalog::bundled().revision())
        ));
    };
    let (file, broken) = match on_disk(fs, path, older).await {
        Ok(found) => found,
        Err(refusal) => return Ok(refusal),
    };
    let in_use = InUse {
        source: if file.is_some() {
            "downloaded"
        } else {
            "bundled"
        },
        catalog: file.as_ref().unwrap_or(Catalog::bundled()),
        broken,
    };
    if older == Older::Refuse && new.revision() < in_use.catalog.revision() {
        return Ok(format!(
            "{} has catalog revision {}, newer than the download's {}. Nothing written (--force writes it).",
            path.display(),
            shown(in_use.catalog.revision()),
            shown(new.revision())
        ));
    }
    let head = in_use.changes_to(&new, aliases);
    if mode == Mode::DryRun {
        return Ok(format!("{head}Nothing written (--dry-run)."));
    }
    write(fs, path, downloaded).await?;
    let path = path.display();
    Ok(format!(
        "{head}Written to {path}: every haest runs on it from its next start."
    ))
}

/// The catalog a download is weighed against: the downloaded one the next
/// start installs, else the bundled one, and why a file there that cannot
/// be used cannot.
struct InUse<'a> {
    catalog: &'a Catalog,
    source: &'static str,
    broken: Option<String>,
}

impl InUse<'_> {
    /// What `new` changes against it, under a line saying which is which; a
    /// broken file says why first.
    fn changes_to(&self, new: &Catalog, aliases: &ModelAliases) -> String {
        let broken = (self.broken.as_ref()).map_or_else(String::new, |why| {
            format!("The downloaded catalog there cannot be used ({why}); this replaces it.\n")
        });
        let changes = CatalogChanges::between(self.catalog, new, aliases);
        format!(
            "{broken}Catalog revision {} against the {} revision {} in use:\n{changes}",
            shown(new.revision()),
            self.source,
            shown(self.catalog.revision())
        )
    }
}

/// What is at the downloaded catalog's path.
enum OnDisk {
    /// The catalog the next start installs; `None` when there is none or
    /// it is no newer than the bundled one.
    Usable(Option<Catalog>),
    /// A catalog of a later format: a newer haest wrote it.
    Later { format: u32 },
    /// One that cannot be used, and why.
    Broken(String),
}

/// The catalog at `path` a download is weighed against (`None`: the
/// bundled one) and why a file there cannot be used; or, for one a newer
/// haest wrote that `older` does not replace, what refuses to.
async fn on_disk(
    fs: &dyn Fs,
    path: &Path,
    older: Older,
) -> Result<(Option<Catalog>, Option<String>), String> {
    match read(fs, path).await {
        OnDisk::Usable(file) => Ok((file, None)),
        OnDisk::Later { format } if older == Older::Refuse => Err(format!(
            "{} is catalog format {format}, written by a newer haest. Nothing written (--force replaces it).",
            path.display()
        )),
        OnDisk::Later { format } => Ok((None, Some(format!("format {format}, a newer haest's")))),
        OnDisk::Broken(why) => Ok((None, Some(why))),
    }
}

async fn read(fs: &dyn Fs, path: &Path) -> OnDisk {
    let text = match read_text_if_present(fs, path).await {
        Ok(Some(text)) => text,
        Ok(None) => return OnDisk::Usable(None),
        Err(e) => return OnDisk::Broken(report(&e)),
    };
    match Catalog::from_published_if_newer(&text) {
        Ok(file) => OnDisk::Usable(file),
        Err(PublishedCatalogError::NewerFormat { format, .. }) => OnDisk::Later { format },
        Err(e) => OnDisk::Broken(report(&e)),
    }
}

/// `downloaded` written to `path`, its dir made, synced to storage before
/// the rename (a crash never leaves it cut short).
async fn write(fs: &dyn Fs, path: &Path, downloaded: &str) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs.create_dir_all(dir)
            .await
            .with_context(|| format!("cannot make {}", dir.display()))?;
    }
    fs.write_whole_synced(path, downloaded.as_bytes())
        .await
        .with_context(|| format!("cannot write {}", path.display()))
}

fn shown(revision: Option<u64>) -> String {
    revision.map_or_else(|| "(none)".into(), |r| r.to_string())
}

#[cfg(test)]
mod tests;
