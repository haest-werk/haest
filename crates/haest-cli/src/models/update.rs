//! `haest models update`: a newer model catalog downloaded from
//! `catalog_url`, checked before anything is written, shown against the
//! catalog in use, and written to `<config_dir>/catalog/models.json`,
//! which every haest installs from its next start while it is newer than
//! the catalog it was built with.

use std::path::Path;

use anyhow::Context;
use haest::{
    config::Loaded,
    core::fs::{Fs, read_text_if_present},
    providers::{Catalog, CatalogChanges, ModelAliases},
    workspace::RealFs,
};

use super::{Mode, fetch};

/// Downloads `models.json` and updates the file this load reads it from.
pub(super) async fn run(loaded: &Loaded, mode: Mode) -> anyhow::Result<String> {
    let text = fetch::file(&loaded.config.catalog_url, "models.json").await?;
    let path = loaded.config.catalog_file();
    update(&RealFs, &path, &text, &loaded.aliases, mode).await
}

/// `downloaded` (a models.json's text) checked, its changes against the
/// catalog in use shown, and written to `path` unless `mode` is a dry run
/// or it is no newer than the bundled catalog. A download that is not a
/// catalog haest takes writes nothing.
///
/// The catalog in use is the one at `path` when it is there, valid and
/// newer than the bundled one (what the next start installs), else the
/// bundled one: this command loads without it, so a broken file never
/// stops the command that mends it.
pub(super) async fn update(
    fs: &dyn Fs,
    path: &Path,
    downloaded: &str,
    aliases: &ModelAliases,
    mode: Mode,
) -> anyhow::Result<String> {
    let new = Catalog::from_published(downloaded)
        .context("the downloaded models.json is not a catalog haest takes; nothing written")?;
    let bundled = Catalog::bundled();
    let (revision, built) = (new.revision(), bundled.revision());
    if revision <= built {
        return Ok(format!(
            "This haest is already at catalog revision {}; the download is revision {}. Nothing written.",
            shown(built),
            shown(revision)
        ));
    }
    let current = in_use(fs, path).await;
    let (now, source) = match &current {
        Some(catalog) => (catalog, "downloaded"),
        None => (bundled, "bundled"),
    };
    let changes = CatalogChanges::between(now, &new, aliases);
    let head = format!(
        "Catalog revision {} against the {source} revision {} in use:\n{changes}",
        shown(revision),
        shown(now.revision())
    );
    if mode == Mode::DryRun {
        return Ok(format!("{head}Nothing written (--dry-run)."));
    }
    if let Some(dir) = path.parent() {
        fs.create_dir_all(dir)
            .await
            .with_context(|| format!("cannot make {}", dir.display()))?;
    }
    // Written whole: a new file renamed over the old (RealFs).
    fs.write_whole(path, downloaded.as_bytes())
        .await
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(format!(
        "{head}Written to {}: every haest runs on it from its next start.",
        path.display()
    ))
}

/// The downloaded catalog at `path` the next start would install: there,
/// valid, and newer than the bundled one.
async fn in_use(fs: &dyn Fs, path: &Path) -> Option<Catalog> {
    let text = read_text_if_present(fs, path).await.ok()??;
    let catalog = Catalog::from_published(&text).ok()?;
    (catalog.revision() > Catalog::bundled().revision()).then_some(catalog)
}

fn shown(revision: Option<u64>) -> String {
    revision.map_or_else(|| "(none)".into(), |r| r.to_string())
}

#[cfg(test)]
mod tests {
    use haest::core::fs::MemFs;

    use super::*;

    const FILE: &str = "/cfg/catalog/models.json";

    /// The bundled models.json at `revision`.
    fn at(revision: u64) -> String {
        let mut file: serde_json::Value =
            serde_json::from_str(include_str!("../../../haest-providers/catalog/models.json"))
                .unwrap();
        file["revision"] = revision.into();
        file.to_string()
    }

    async fn updated(fs: &MemFs, downloaded: &str, mode: Mode) -> anyhow::Result<String> {
        update(fs, Path::new(FILE), downloaded, &ModelAliases::new(), mode).await
    }

    fn bundled() -> u64 {
        Catalog::bundled().revision().unwrap()
    }

    #[tokio::test]
    async fn a_newer_catalog_is_written_and_a_dry_run_writes_nothing() {
        let fs = MemFs::new();
        let newer = at(bundled() + 1);
        updated(&fs, &newer, Mode::DryRun).await.unwrap();
        assert!(!fs.exists(Path::new(FILE)).await, "a dry run wrote");
        updated(&fs, &newer, Mode::Write).await.unwrap();
        let written = fs.read_to_string(Path::new(FILE)).await.unwrap();
        assert_eq!(written, newer, "written byte for byte as downloaded");
    }

    /// A download that is not a catalog haest takes, or one no newer than
    /// the bundled catalog, writes nothing and leaves a file there as it
    /// was.
    #[tokio::test]
    async fn an_invalid_or_older_download_writes_nothing() {
        let kept = at(bundled() + 1);
        let fs = MemFs::from_files([(FILE, kept.as_str())]);
        let no_revision = r#"{"defaultModel": "a:m", "groups": []}"#;
        assert!(updated(&fs, no_revision, Mode::Write).await.is_err());
        assert!(updated(&fs, "<html>", Mode::Write).await.is_err());
        for revision in [bundled(), bundled() - 1] {
            updated(&fs, &at(revision), Mode::Write).await.unwrap();
        }
        let left = fs.read_to_string(Path::new(FILE)).await.unwrap();
        assert_eq!(left, kept);
    }

    /// A file there that is broken (what fails every other command's load)
    /// is replaced by a good download.
    #[tokio::test]
    async fn a_broken_file_is_replaced_by_a_good_download() {
        let fs = MemFs::from_files([(FILE, "not json")]);
        let newer = at(bundled() + 1);
        updated(&fs, &newer, Mode::Write).await.unwrap();
        assert_eq!(fs.read_to_string(Path::new(FILE)).await.unwrap(), newer);
    }
}
