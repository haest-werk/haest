//! Which catalog [`Catalog::builtin`] is: the one bundled with haest, or a
//! newer one `haest models update` downloaded, which the host installs for
//! the process ([`Catalog::install`]). Nothing here reads a file: the host
//! hands the downloaded text in.

use std::{
    fmt,
    sync::{LazyLock, OnceLock},
};

use super::Catalog;

const BUNDLED: &str = include_str!("../../catalog/models.json");

static BUNDLED_CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    Catalog::from_json(BUNDLED).expect("the bundled catalog/models.json is valid")
});

/// A downloaded catalog the host installed: set once, for the life of the
/// process, and only ever with one newer than the bundled catalog.
static INSTALLED: OnceLock<Catalog> = OnceLock::new();

/// Which catalog [`Catalog::builtin`] returns: the bundled one, or a newer
/// downloaded one the host installed ([`Catalog::install`]).
///
/// Shown, it is `bundled` or `downloaded`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CatalogSource {
    /// The catalog compiled into haest ([`Catalog::bundled`]).
    Bundled,
    /// A newer one downloaded by `haest models update`, installed for the
    /// process.
    Downloaded,
}

impl CatalogSource {
    /// `bundled` or `downloaded`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Downloaded => "downloaded",
        }
    }
}

impl fmt::Display for CatalogSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why [`Catalog::from_published`] refused a models.json.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PublishedCatalogError {
    /// It is not JSON of the catalog's shape.
    #[error("not a haest models.json")]
    Parse {
        /// Where the JSON broke, or what it lacks.
        #[source]
        source: serde_json::Error,
    },
    /// It has no `revision`, so it cannot be told newer or older than the
    /// bundled catalog.
    #[error("models.json has no revision")]
    NoRevision,
    /// Its `defaultModel` is none of its rows.
    #[error("models.json does not list its default model {default_model}")]
    DefaultNotListed {
        /// The `defaultModel` it names.
        default_model: String,
    },
}

/// Why [`Catalog::install`] did not install a catalog.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CatalogInstallError {
    /// A catalog of another revision was installed before: it stays
    /// [`Catalog::builtin`]'s until the process ends.
    #[error("haest runs on the downloaded catalog of revision {installed} until it restarts")]
    Installed {
        /// The revision installed before.
        installed: u64,
        /// The revision offered now, if it has one.
        offered: Option<u64>,
    },
}

impl Catalog {
    /// The catalog haest runs on: a newer downloaded one the host installed
    /// for this process ([`install`](Self::install)), else the one bundled
    /// with haest ([`bundled`](Self::bundled)).
    /// [`builtin_source`](Self::builtin_source) says which.
    ///
    /// Every haest binary installs `<config dir>/catalog/models.json` when
    /// its settings are loaded and the file is newer (haest-config's
    /// `Loader::with_downloaded_catalog`); a host that installs nothing always
    /// gets the bundled catalog, and nothing here reads a file.
    pub fn builtin() -> &'static Catalog {
        INSTALLED.get().unwrap_or(&BUNDLED_CATALOG)
    }

    /// The catalog bundled with haest, parsed on first use, whatever
    /// [`builtin`](Self::builtin) returns.
    pub fn bundled() -> &'static Catalog {
        &BUNDLED_CATALOG
    }

    /// Which catalog [`builtin`](Self::builtin) returns.
    pub fn builtin_source() -> CatalogSource {
        match INSTALLED.get() {
            Some(_) => CatalogSource::Downloaded,
            None => CatalogSource::Bundled,
        }
    }

    /// A models.json as haest publishes it, what `haest models update`
    /// downloads: the catalog's shape ([`from_json`](Self::from_json)), with
    /// a `revision`, and a `defaultModel` that is one of its rows.
    ///
    /// # Errors
    ///
    /// A [`PublishedCatalogError`] saying which of those it is not.
    pub fn from_published(json: &str) -> Result<Self, PublishedCatalogError> {
        let catalog =
            Self::from_json(json).map_err(|source| PublishedCatalogError::Parse { source })?;
        if catalog.revision.is_none() {
            return Err(PublishedCatalogError::NoRevision);
        }
        if catalog.model(catalog.default_model()).is_none() {
            let default_model = catalog.default_model.clone();
            return Err(PublishedCatalogError::DefaultNotListed { default_model });
        }
        Ok(catalog)
    }

    /// Makes this catalog [`builtin`](Self::builtin)'s for the rest of the
    /// process when it is newer than the bundled one: its revision strictly
    /// greater. One of the bundled revision, an older one or one without a
    /// revision leaves the bundled catalog in place, so a fresh install of
    /// haest is never overridden by an older download. Says which one
    /// `builtin` returns now; installing the same revision again is
    /// `Ok(Downloaded)`.
    ///
    /// # Errors
    ///
    /// [`CatalogInstallError::Installed`] when a catalog of another revision
    /// was installed before: `builtin` keeps that one until the process
    /// ends.
    pub fn install(self) -> Result<CatalogSource, CatalogInstallError> {
        let offered = self.revision;
        if INSTALLED.get().is_none() && !newer(offered, Self::bundled().revision) {
            return Ok(CatalogSource::Bundled);
        }
        // Only a catalog newer than the bundled one, so with a revision, is
        // ever installed.
        match INSTALLED.get_or_init(|| self).revision {
            Some(installed) if Some(installed) != offered => {
                Err(CatalogInstallError::Installed { installed, offered })
            }
            _ => Ok(CatalogSource::Downloaded),
        }
    }
}

/// Whether a catalog of revision `offered` takes the place of one of
/// `bundled`: strictly newer. A tie or an older one does not, nor one
/// without a revision.
pub(super) fn newer(offered: Option<u64>, bundled: Option<u64>) -> bool {
    offered.is_some() && offered > bundled
}
