//! The downloaded catalog: what is accepted, and which one wins.

use super::{
    Catalog, CatalogInstallError, CatalogSource, PublishedCatalogError,
    installed::{FORMAT, supersedes_bundled},
};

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
    let bundled = Catalog::bundled().revision();
    assert!(supersedes_bundled(bundled.map(|r| r + 1)));
    assert!(!supersedes_bundled(bundled), "a tie stays bundled");
    assert!(
        !supersedes_bundled(bundled.map(|r| r - 1)),
        "an older one stays bundled"
    );
    assert!(!supersedes_bundled(None));
}

/// A file no newer than the bundled catalog is read no further than its
/// revision: one left by an older haest, in a shape this one does not
/// read, or of a later format, never stops it. One that would win is read
/// whole, and refused when it cannot be used.
#[test]
fn superseding_reads_a_file_no_newer_no_further_than_its_revision() {
    let bundled = Catalog::bundled().revision().unwrap();
    let stale = format!(r#"{{"revision": {bundled}, "format": 99, "groups": "an old shape"}}"#);
    assert!(Catalog::superseding(&stale).unwrap().is_none());
    let newer = bundled_at(bundled + 1);
    let mut file: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
    file["revision"] = (bundled + 1).into();
    let read = Catalog::superseding(&file.to_string()).unwrap().unwrap();
    assert_eq!(read.revision(), newer.revision());
    file["groups"] = "an old shape".into();
    assert!(matches!(
        Catalog::superseding(&file.to_string()),
        Err(PublishedCatalogError::Parse { .. })
    ));
    assert!(matches!(
        Catalog::superseding("<html>"),
        Err(PublishedCatalogError::Parse { .. })
    ));
    assert!(matches!(
        Catalog::superseding(r#"{"groups": "any"}"#),
        Err(PublishedCatalogError::NoRevision)
    ));
}

/// A models.json of a later format is refused as one, before its shape is
/// read: a newer haest reads it. One without a `format` is format 1.
#[test]
fn a_later_format_is_refused_as_one() {
    let mut file: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
    assert_eq!(file["format"], FORMAT, "the bundled file says its format");
    file["format"] = (FORMAT + 1).into();
    file["groups"] = "a new shape".into();
    let refused = Catalog::from_published(&file.to_string());
    assert!(matches!(
        refused,
        Err(PublishedCatalogError::NewerFormat { format, supported })
            if format == FORMAT + 1 && supported == FORMAT
    ));
    let mut file: serde_json::Value = serde_json::from_str(BUNDLED).unwrap();
    file.as_object_mut().unwrap().remove("format");
    assert!(Catalog::from_published(&file.to_string()).is_ok());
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
