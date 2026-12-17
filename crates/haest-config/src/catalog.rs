//! The model catalog `haest models update` downloaded
//! ([`Config::catalog_file`](crate::Config::catalog_file)), installed as
//! haest-providers' `Catalog::builtin` when it is newer than the bundled one
//! ([`Loader::with_downloaded_catalog`](crate::Loader::with_downloaded_catalog)).

use std::path::Path;

use haest_core::{
    error::report,
    fs::{Fs, read_text_if_present},
};
use haest_providers::{Catalog, PublishedCatalogError};

use crate::ConfigError;

/// Reads `path` through `fs` and installs its catalog for the process when
/// it is newer than the bundled one; no file installs nothing, and one no
/// newer is read no further than its revision (one left by an older haest
/// never stops this one). A catalog installed earlier in the process stays,
/// and a note says the newer one waits for a restart.
///
/// Fails closed (RS-INT-11): a file that is there and newer, or whose
/// revision cannot be read, but that cannot be used is an error naming it
/// and both ways out, never the bundled catalog in its place.
pub(crate) async fn install(
    fs: &dyn Fs,
    path: &Path,
    notes: &mut Vec<String>,
) -> Result<(), ConfigError> {
    let path = path.to_path_buf();
    let text = match read_text_if_present(fs, &path).await {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(()),
        Err(source) => return Err(ConfigError::CatalogRead { path, source }),
    };
    let catalog = match Catalog::from_published_if_newer(&text) {
        Ok(Some(catalog)) => catalog,
        Ok(None) => return Ok(()),
        Err(PublishedCatalogError::NewerFormat { format, supported }) => {
            return Err(ConfigError::CatalogFormat {
                path,
                format,
                supported,
            });
        }
        Err(source) => return Err(ConfigError::Catalog { path, source }),
    };
    if let Err(e) = catalog.install() {
        notes.push(format!("{}: {}", path.display(), report(&e)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use haest_core::fs::MemFs;
    use haest_providers::CatalogSource;

    use super::*;

    const FILE: &str = "/cfg/catalog/models.json";

    async fn installed(text: &str) -> Result<Vec<String>, ConfigError> {
        let fs = MemFs::from_files([(FILE, text)]);
        let mut notes = Vec::new();
        install(&fs, Path::new(FILE), &mut notes).await?;
        Ok(notes)
    }

    /// The bundled models.json at `revision`, with `edit` made to it.
    fn at(revision: u64, edit: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut file: serde_json::Value =
            serde_json::from_str(include_str!("../../haest-providers/catalog/models.json"))
                .unwrap();
        file["revision"] = revision.into();
        edit(&mut file);
        file.to_string()
    }

    fn bundled() -> u64 {
        Catalog::bundled().revision().unwrap()
    }

    /// A downloaded catalog that is there, newer, and not one haest takes
    /// stops the load: the bundled one never quietly stands in for it. One
    /// of a later format says a newer haest reads it.
    #[tokio::test]
    async fn a_newer_downloaded_catalog_that_cannot_be_used_fails_the_load() {
        let unlisted = at(bundled() + 1, |f| f["defaultModel"] = "a:x".into());
        let e = installed(&unlisted).await.unwrap_err();
        assert!(matches!(
            &e,
            ConfigError::Catalog { path, source: PublishedCatalogError::DefaultNotListed { .. } }
                if path == Path::new(FILE)
        ));
        // The one test of the words: they name the file and both ways out.
        let shown = report(&e);
        assert!(shown.contains("haest models update"), "{shown}");
        assert!(shown.contains("/cfg/catalog"), "{shown}");
        let e = installed("not json").await.unwrap_err();
        assert!(matches!(
            e,
            ConfigError::Catalog {
                source: PublishedCatalogError::Parse { .. },
                ..
            }
        ));
        let later = at(bundled() + 1, |f| f["format"] = 2.into());
        let e = installed(&later).await.unwrap_err();
        assert!(matches!(
            e,
            ConfigError::CatalogFormat {
                format: 2,
                supported: 1,
                ..
            }
        ));
    }

    /// No file installs nothing; one no newer than the bundled catalog
    /// leaves the bundled one in place, quietly, whatever its shape: an
    /// upgrade never stops on a file an older haest downloaded.
    #[tokio::test]
    async fn no_file_or_an_older_one_keeps_the_bundled_catalog() {
        let mut notes = Vec::new();
        install(&MemFs::new(), Path::new(FILE), &mut notes)
            .await
            .unwrap();
        notes.extend(installed(&at(bundled(), |_| {})).await.unwrap());
        let old_shape = at(bundled(), |f| f["groups"] = "an old shape".into());
        notes.extend(installed(&old_shape).await.unwrap());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(Catalog::builtin_source(), CatalogSource::Bundled);
    }
}
