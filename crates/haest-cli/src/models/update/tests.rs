use haest::core::fs::MemFs;

use super::*;

const FILE: &str = "/cfg/catalog/models.json";

/// The bundled models.json at `revision`.
fn at(revision: u64) -> String {
    let mut file: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../haest-providers/catalog/models.json"
    ))
    .unwrap();
    file["revision"] = revision.into();
    file.to_string()
}

async fn updated(fs: &MemFs, downloaded: &str, older: Older, mode: Mode) -> anyhow::Result<String> {
    let aliases = ModelAliases::new();
    update(fs, Path::new(FILE), downloaded, &aliases, older, mode).await
}

async fn left(fs: &MemFs) -> String {
    fs.read_to_string(Path::new(FILE)).await.unwrap()
}

fn bundled() -> u64 {
    Catalog::bundled().revision().unwrap()
}

#[tokio::test]
async fn a_newer_catalog_is_written_and_a_dry_run_writes_nothing() {
    let fs = MemFs::new();
    let newer = at(bundled() + 1);
    updated(&fs, &newer, Older::Refuse, Mode::DryRun)
        .await
        .unwrap();
    assert!(!fs.exists(Path::new(FILE)).await, "a dry run wrote");
    updated(&fs, &newer, Older::Refuse, Mode::Write)
        .await
        .unwrap();
    assert_eq!(
        left(&fs).await,
        newer,
        "written byte for byte as downloaded"
    );
}

/// A download that is not a catalog haest takes, or one no newer than
/// the bundled catalog, writes nothing and leaves a file there as it
/// was.
#[tokio::test]
async fn an_invalid_or_older_download_writes_nothing() {
    let kept = at(bundled() + 1);
    let fs = MemFs::from_files([(FILE, kept.as_str())]);
    let no_revision = r#"{"defaultModel": "a:m", "groups": []}"#;
    for bad in [no_revision, "<html>"] {
        let refused = updated(&fs, bad, Older::Write, Mode::Write).await;
        assert!(refused.is_err(), "{bad}");
    }
    for revision in [bundled(), bundled() - 1] {
        updated(&fs, &at(revision), Older::Write, Mode::Write)
            .await
            .unwrap();
    }
    assert_eq!(left(&fs).await, kept);
}

/// A download older than the catalog already downloaded (a mirror that
/// lags) is not written over it, unless `--force`.
#[tokio::test]
async fn a_download_older_than_the_one_there_is_written_only_with_force() {
    let there = at(bundled() + 2);
    let fs = MemFs::from_files([(FILE, there.as_str())]);
    let older = at(bundled() + 1);
    updated(&fs, &older, Older::Refuse, Mode::Write)
        .await
        .unwrap();
    assert_eq!(left(&fs).await, there, "an older download was written");
    updated(&fs, &older, Older::Write, Mode::Write)
        .await
        .unwrap();
    assert_eq!(left(&fs).await, older);
}

/// A file there that is broken (what fails every other command's load)
/// is replaced by a good download, and why it was broken is shown.
#[tokio::test]
async fn a_broken_file_is_replaced_by_a_good_download_saying_why() {
    let fs = MemFs::from_files([(FILE, "not json")]);
    let newer = at(bundled() + 1);
    let shown = updated(&fs, &newer, Older::Refuse, Mode::Write)
        .await
        .unwrap();
    let why = report(&Catalog::from_published_if_newer("not json").unwrap_err());
    assert!(shown.contains(&why), "the reason is carried: {shown}");
    assert_eq!(left(&fs).await, newer);
}

/// A catalog of a later format there was written by a newer haest: it is
/// not broken, and only `--force` replaces it.
#[tokio::test]
async fn a_newer_haests_catalog_there_is_replaced_only_with_force() {
    let later = r#"{"format": 2, "revision": "a new shape"}"#;
    let fs = MemFs::from_files([(FILE, later)]);
    let newer = at(bundled() + 1);
    updated(&fs, &newer, Older::Refuse, Mode::Write)
        .await
        .unwrap();
    assert_eq!(
        left(&fs).await,
        later,
        "a newer haest's catalog was replaced"
    );
    updated(&fs, &newer, Older::Write, Mode::Write)
        .await
        .unwrap();
    assert_eq!(left(&fs).await, newer);
}
