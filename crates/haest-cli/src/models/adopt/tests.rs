use haest::{
    config::Loader,
    core::fs::MemFs,
    providers::{__private::ProposalError, ModelAliases},
    settings::Settings,
};

use super::*;

const CONFIG: &str = "/home/me/.config/haest/config.toml";
const PROPOSAL: &str = r#"{
  "format": 1,
  "aliases": {
    "opus": { "family": "anthropic", "tier": "opus" },
    "grok": { "family": "x-ai" }
  }
}"#;

async fn adopted(fs: &MemFs, overwrite: Overwrite, mode: Mode) -> anyhow::Result<Adopted> {
    adopt(fs, Path::new(CONFIG), PROPOSAL, overwrite, mode).await
}

async fn text(fs: &MemFs) -> String {
    fs.read_to_string(Path::new(CONFIG))
        .await
        .unwrap_or_default()
}

/// The aliases the file at CONFIG gives, as the loader reads them back.
async fn loaded(fs: &MemFs) -> ModelAliases {
    let settings = Settings::bare("/w", "/home/me");
    let loaded = Loader::new(settings).user_file().load(fs).await.unwrap();
    loaded.aliases
}

#[tokio::test]
async fn adopting_writes_each_proposed_alias_as_a_selector_and_keeps_the_rest() {
    let fs = MemFs::from_files([(CONFIG, "# mine\nmodel = \"a:b\"\n")]);
    let done = adopted(&fs, Overwrite::Keep, Mode::Write).await.unwrap();
    assert_eq!(done.added, ["grok", "opus"]);
    assert!(text(&fs).await.starts_with("# mine\nmodel = \"a:b\"\n"));
    let aliases = loaded(&fs).await;
    let opus = aliases.alias("opus").unwrap();
    assert!(opus.specs()[0].contains("opus"), "{opus:?}");
    assert!(aliases.alias("grok").is_some());
}

#[tokio::test]
async fn an_alias_the_user_has_is_kept_unless_overwrite() {
    let mine = "[model_aliases]\nopus = \"a:mine\"\n";
    let fs = MemFs::from_files([(CONFIG, mine)]);
    let done = adopted(&fs, Overwrite::Keep, Mode::Write).await.unwrap();
    assert_eq!(
        (done.added, done.kept),
        (vec!["grok".into()], vec!["opus".into()])
    );
    assert_eq!(loaded(&fs).await.alias("opus").unwrap().specs(), ["a:mine"]);
    let done = adopted(&fs, Overwrite::Replace, Mode::Write).await.unwrap();
    assert_eq!(done.replaced, ["grok", "opus"]);
    let opus = loaded(&fs).await.alias("opus").unwrap();
    assert_ne!(opus.specs(), ["a:mine"]);
}

/// An alias the user wrote in another case is theirs all the same: a name
/// is one alias whatever its case, as the loader reads it.
#[tokio::test]
async fn an_alias_the_user_has_in_another_case_is_kept_or_replaced_whole() {
    let fs = MemFs::from_files([(CONFIG, "[model_aliases]\nOpus = \"a:mine\"\n")]);
    let done = adopted(&fs, Overwrite::Keep, Mode::Write).await.unwrap();
    assert_eq!(done.kept, ["opus"]);
    assert_eq!(loaded(&fs).await.alias("opus").unwrap().specs(), ["a:mine"]);
    let done = adopted(&fs, Overwrite::Replace, Mode::Write).await.unwrap();
    assert!(done.replaced.contains(&"opus".to_string()), "{done:?}");
    let written = text(&fs).await;
    assert!(!written.contains("Opus"), "{written}");
    assert_ne!(loaded(&fs).await.alias("opus").unwrap().specs(), ["a:mine"]);
}

#[tokio::test]
async fn a_dry_run_writes_nothing() {
    let fs = MemFs::from_files([(CONFIG, "model = \"a:b\"\n")]);
    let done = adopted(&fs, Overwrite::Replace, Mode::DryRun)
        .await
        .unwrap();
    assert_eq!(done.added, ["grok", "opus"]);
    assert_eq!(text(&fs).await, "model = \"a:b\"\n");
    let none = MemFs::new();
    adopted(&none, Overwrite::Keep, Mode::DryRun).await.unwrap();
    assert!(!none.exists(Path::new(CONFIG)).await);
}

/// One alias the loader would refuse, a later format, or a file that is
/// not the proposal, writes nothing at all; a key of an alias this haest
/// does not know is passed over.
#[tokio::test]
async fn a_bad_proposal_writes_nothing() {
    let fs = MemFs::from_files([(CONFIG, "model = \"a:b\"\n")]);
    let bad = [
        r#"{"aliases": {"ok": {"family": "a"}, "two words": {"family": "a"}}}"#,
        r#"{"aliases": {"ok": {"family": ""}}}"#,
        r#"{"format": 2, "aliases": "a new shape"}"#,
        r#"{"ok": {"family": "a"}}"#,
        "<html>",
    ];
    let adopting = |proposal| {
        adopt(
            &fs,
            Path::new(CONFIG),
            proposal,
            Overwrite::Keep,
            Mode::Write,
        )
    };
    for proposal in bad {
        assert!(adopting(proposal).await.is_err(), "{proposal}");
    }
    let later = adopting(bad[2]).await.unwrap_err();
    assert!(matches!(
        later.downcast_ref(),
        Some(ProposalError::NewerFormat { format: 2, .. })
    ));
    assert_eq!(text(&fs).await, "model = \"a:b\"\n");
    let more = r#"{"aliases": {"ok": {"family": "a", "since": 4}}}"#;
    assert_eq!(adopting(more).await.unwrap().added, ["ok"]);
}
