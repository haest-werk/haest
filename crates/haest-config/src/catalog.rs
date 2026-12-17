//! The model catalog `haest models update` downloaded
//! ([`Config::catalog_file`](crate::Config::catalog_file)), installed as
//! haest-providers' `Catalog::builtin` when it is newer than the bundled one
//! ([`Loader::with_downloaded_catalog`](crate::Loader::with_downloaded_catalog)).

use std::path::Path;

use haest_core::{
    error::report,
    fs::{Fs, read_text_if_present},
};
use haest_providers::Catalog;

use crate::ConfigError;

/// Reads `path` through `fs` and installs its catalog for the process when
/// it is newer than the bundled one; no file installs nothing. A catalog
/// installed earlier in the process stays, and a note says the newer one
/// waits for a restart.
///
/// Fails closed (RS-INT-11): a file that is there but cannot be read or
/// used is an error naming it and both ways out, never the bundled catalog
/// in its place.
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
    let catalog = match Catalog::from_published(&text) {
        Ok(catalog) => catalog,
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
    use haest_providers::{CatalogSource, PublishedCatalogError};

    use super::*;

    const FILE: &str = "/cfg/catalog/models.json";

    async fn installed(text: &str) -> Result<Vec<String>, ConfigError> {
        let fs = MemFs::from_files([(FILE, text)]);
        let mut notes = Vec::new();
        install(&fs, Path::new(FILE), &mut notes).await?;
        Ok(notes)
    }

    /// A downloaded catalog that is there and not one haest takes stops the
    /// load: the bundled one never quietly stands in for it.
    #[tokio::test]
    async fn a_downloaded_catalog_that_cannot_be_used_fails_the_load() {
        let no_revision = r#"{"defaultModel": "a:m", "groups": []}"#;
        let e = installed(no_revision).await.unwrap_err();
        assert!(matches!(
            &e,
            ConfigError::Catalog { path, source: PublishedCatalogError::NoRevision }
                if path == Path::new(FILE)
        ));
        let shown = report(&e);
        assert!(shown.contains("haest models update"), "{shown}");
        assert!(shown.contains("/cfg/catalog"), "{shown}");
        let e = installed("not json").await.unwrap_err();
        assert!(matches!(e, ConfigError::Catalog { .. }), "{e}");
    }

    /// No file installs nothing; one no newer than the bundled catalog
    /// leaves the bundled one in place, quietly.
    #[tokio::test]
    async fn no_file_or_an_older_one_keeps_the_bundled_catalog() {
        let mut notes = Vec::new();
        install(&MemFs::new(), Path::new(FILE), &mut notes)
            .await
            .unwrap();
        let mut older: serde_json::Value =
            serde_json::from_str(include_str!("../../haest-providers/catalog/models.json"))
                .unwrap();
        older["revision"] = Catalog::bundled().revision().unwrap().into();
        notes.extend(installed(&older.to_string()).await.unwrap());
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(Catalog::builtin_source(), CatalogSource::Bundled);
    }
}
