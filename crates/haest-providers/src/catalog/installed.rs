//! Which catalog [`Catalog::builtin`] is: the one bundled with haest, or a
//! newer one `haest models update` downloaded, which the host installs for
//! the process ([`Catalog::install`]). Nothing here reads a file: the host
//! hands the downloaded text in.

use std::{
    fmt,
    sync::{LazyLock, OnceLock},
};

use serde::Deserialize;

use super::Catalog;

/// The models.json `format` this haest reads. A file of a later one is a
/// shape it may misread: refused, never guessed at. One without a
/// `format` is format 1.
pub(super) const FORMAT: u32 = 1;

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

impl fmt::Display for CatalogSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Bundled => "bundled",
            Self::Downloaded => "downloaded",
        })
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
    /// Its `format` is a later one than this haest reads: a newer haest
    /// reads it.
    #[error(
        "models.json is format {format}, and this haest reads format {supported}: a newer haest reads it"
    )]
    NewerFormat {
        /// The file's `format`.
        format: u32,
        /// The one this haest reads.
        supported: u32,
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
    /// downloads: of a `format` this haest reads, the catalog's shape
    /// ([`from_json`](Self::from_json)), with a `revision`, and a
    /// `defaultModel` that is one of its rows.
    ///
    /// # Errors
    ///
    /// A [`PublishedCatalogError`] saying which of those it is not.
    pub fn from_published(json: &str) -> Result<Self, PublishedCatalogError> {
        if revision_of(json)?.is_none() {
            return Err(PublishedCatalogError::NoRevision);
        }
        let catalog =
            Self::from_json(json).map_err(|source| PublishedCatalogError::Parse { source })?;
        if catalog.model(catalog.default_model()).is_none() {
            let default_model = catalog.default_model.clone();
            return Err(PublishedCatalogError::DefaultNotListed { default_model });
        }
        Ok(catalog)
    }

    /// A downloaded models.json read as the catalog that takes the bundled
    /// one's place: `None` when its revision is not strictly greater than
    /// the bundled one's (only its `format` and `revision` are read then,
    /// so a file left from an older haest, in a shape this one no longer
    /// reads, never stops it), else the catalog, read as
    /// [`from_published`](Self::from_published) reads it. What a host installs at start ([`install`](Self::install)),
    /// and what `haest models update` weighs a download and the file in use
    /// by.
    ///
    /// # Errors
    ///
    /// [`PublishedCatalogError::NewerFormat`] for a later `format`,
    /// [`PublishedCatalogError::Parse`] when not even its `revision` can be
    /// read, [`PublishedCatalogError::NoRevision`] when it has none (it
    /// cannot be told older); for one that would win, any
    /// [`from_published`](Self::from_published) error.
    pub fn from_published_if_newer(json: &str) -> Result<Option<Self>, PublishedCatalogError> {
        let Some(revision) = revision_of(json)? else {
            return Err(PublishedCatalogError::NoRevision);
        };
        if !supersedes_bundled(Some(revision)) {
            return Ok(None);
        }
        Self::from_published(json).map(Some)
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
        if INSTALLED.get().is_none() && !supersedes_bundled(offered) {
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

/// Whether a catalog of revision `offered` takes the bundled one's place:
/// strictly newer. A tie or an older one does not, nor one without a
/// revision (`None` is below every revision).
pub(super) fn supersedes_bundled(offered: Option<u64>) -> bool {
    offered > Catalog::bundled().revision
}

/// A models.json's `revision`, read after its `format` and alone: a file
/// of a later format is refused as one, whatever it made of `revision`,
/// and nothing else of the file is read.
fn revision_of(json: &str) -> Result<Option<u64>, PublishedCatalogError> {
    let parse = |source| PublishedCatalogError::Parse { source };
    let Format { format } = serde_json::from_str(json).map_err(parse)?;
    if format > FORMAT {
        let supported = FORMAT;
        return Err(PublishedCatalogError::NewerFormat { format, supported });
    }
    let Revision { revision } = serde_json::from_str(json).map_err(parse)?;
    Ok(revision)
}

/// The one key read before any other.
#[derive(Deserialize)]
struct Format {
    #[serde(default = "first_format")]
    format: u32,
}

/// Read only once the format is one this haest reads.
#[derive(Deserialize)]
struct Revision {
    #[serde(default)]
    revision: Option<u64>,
}

fn first_format() -> u32 {
    1
}
