//! The downloaded catalog: what is accepted, and which one wins.

use super::{Catalog, CatalogInstallError, CatalogSource, PublishedCatalogError, installed::newer};

const BUNDLED: &str = include_str!("../../catalog/models.json");

/// The bundled models.json with its revision set to `revision`.
fn bundled_at(revision: u64) -> Catalog {
    let mut file: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
    file["revision"] = revision.into();
    Catalog::from_published(&file.to_string()).unwrap()
}

/// Every change to models.json bumps its revision, which a downloaded one
/// is told newer or older by: the bundled file must have one.
#[test]
fn the_bundled_catalog_has_a_revision() {
    assert!(Catalog::bundled().revision().is_some_and(|r| r >= 1));
}

#[test]
fn only_a_strictly_newer_revision_takes_the_bundled_ones_place() {
    assert!(newer(Some(4), Some(3)));
    assert!(!newer(Some(3), Some(3)), "a tie stays bundled");
    assert!(!newer(Some(2), Some(3)), "an older one stays bundled");
    assert!(!newer(None, Some(3)));
}

/// A download without a revision, whose default is none of its rows, or
/// that is not a catalog, is refused before anything takes it.
#[test]
fn a_published_catalog_needs_a_revision_and_its_default_among_its_rows() {
    let rows = r#""groups": [{"label": "A", "models": [{"spec": "a:m", "label": "M", "input": ["text"], "contextWindow": 1}]}]"#;
    let file = |head: &str| format!("{{{head}, {rows}}}");
    let ok = Catalog::from_published(&file(r#""revision": 9, "defaultModel": "a:m""#));
    assert_eq!(ok.unwrap().revision(), Some(9));
    assert!(matches!(
        Catalog::from_published(&file(r#""defaultModel": "a:m""#)),
        Err(PublishedCatalogError::NoRevision)
    ));
    assert!(matches!(
        Catalog::from_published(&file(r#""revision": 9, "defaultModel": "a:x""#)),
        Err(PublishedCatalogError::DefaultNotListed { default_model }) if default_model == "a:x"
    ));
    assert!(matches!(
        Catalog::from_published("<html>"),
        Err(PublishedCatalogError::Parse { .. })
    ));
}

/// The one test that installs: the process keeps what it installs. The
/// newer catalog it installs has the bundled rows, so no other test in
/// this binary sees a different row.
#[test]
fn install_takes_a_newer_catalog_whole_and_keeps_it_for_the_process() {
    let bundled = Catalog::bundled().revision().unwrap();
    let not_newer = [bundled, bundled - 1];
    for revision in not_newer {
        assert_eq!(bundled_at(revision).install(), Ok(CatalogSource::Bundled));
        assert!(std::ptr::eq(Catalog::builtin(), Catalog::bundled()));
        assert_eq!(Catalog::builtin_source(), CatalogSource::Bundled);
    }
    assert_eq!(
        bundled_at(bundled + 1).install(),
        Ok(CatalogSource::Downloaded)
    );
    assert_eq!(Catalog::builtin().revision(), Some(bundled + 1));
    assert_eq!(Catalog::builtin_source(), CatalogSource::Downloaded);
    // The same revision again (a second load in one process) is no change.
    assert_eq!(
        bundled_at(bundled + 1).install(),
        Ok(CatalogSource::Downloaded)
    );
    let later = bundled_at(bundled + 2).install();
    let kept = CatalogInstallError::Installed {
        installed: bundled + 1,
        offered: Some(bundled + 2),
    };
    assert_eq!(later, Err(kept));
    assert_eq!(Catalog::builtin().revision(), Some(bundled + 1));
}
