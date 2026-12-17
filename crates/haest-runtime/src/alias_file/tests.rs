use haest_core::fs::MemFs;
use toml_edit::DocumentMut;

use super::*;

fn specs(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn edited(config: &str, edit: impl FnOnce(&mut AliasFile) -> bool) -> (String, bool) {
    let mut file = AliasFile::parse(config).unwrap();
    let had = edit(&mut file);
    (file.text(), had)
}

/// `/alias Opus` and `/unalias OPUS` reach the user's `opus`: one alias a
/// name, whatever its case, as the loader reads them.
#[test]
fn a_name_in_another_case_is_the_same_alias() {
    let config = "[model_aliases]\nOpus = \"a:mine\"\nkeep = \"k:k\"\n";
    let file = AliasFile::parse(config).unwrap();
    assert!(file.contains("opus") && file.contains("OPUS"));
    let (text, had) = edited(config, |f| f.set_specs("opus", &specs(&["a:new"])));
    assert!(had);
    let table: DocumentMut = text.parse().unwrap();
    let aliases = table["model_aliases"].as_table().unwrap();
    assert!(aliases.get("Opus").is_none(), "{text}");
    assert_eq!(aliases["opus"].as_str(), Some("a:new"));
    let (text, had) = edited(config, |f| f.remove("OPUS"));
    assert!(had);
    assert!(!text.contains("Opus") && text.contains("keep"), "{text}");
}

/// Its Debug names the aliases and nothing else of the file, which may
/// hold a key or a token.
#[test]
fn its_debug_shows_the_alias_names_and_hides_the_rest_of_the_file() {
    let config = "broker_url = \"https://me:hunter2@broker\"\n[env]\nKEY = \"sk-secret\"\n[model_aliases]\nfast = \"a:b\"\n";
    let shown = format!("{:?}", AliasFile::parse(config).unwrap());
    assert!(shown.contains("fast"), "{shown}");
    for secret in ["hunter2", "sk-secret", "broker_url", "KEY"] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[test]
fn an_alias_is_written_into_the_users_table_and_the_rest_is_kept() {
    let config = "# mine\nmodel = \"haiku\" # the cheap one\n\n[model_aliases]\nold = \"a:b\"\n";
    let one = specs(&["anthropic:claude-haiku-5-5"]);
    let (text, had) = edited(config, |f| f.set_specs("fast", &one));
    assert!(!had);
    assert!(
        text.starts_with("# mine\nmodel = \"haiku\" # the cheap one\n"),
        "{text}"
    );
    let table: DocumentMut = text.parse().unwrap();
    let aliases = table["model_aliases"].as_table().unwrap();
    assert_eq!(aliases["fast"].as_str(), Some("anthropic:claude-haiku-5-5"));
    assert_eq!(aliases["old"].as_str(), Some("a:b"));
    let (text, had) = edited(&text, |f| f.set_specs("fast", &specs(&["a:x", "b:y"])));
    assert!(had);
    let table: DocumentMut = text.parse().unwrap();
    assert_eq!(table["model_aliases"]["fast"].as_array().unwrap().len(), 2);
    let (text, had) = edited(&text, |f| f.remove("fast"));
    assert!(had);
    let table: DocumentMut = text.parse().unwrap();
    assert!(table["model_aliases"].get("fast").is_none());
    assert_eq!(table["model"].as_str(), Some("haiku"));
    // The last one taken away takes its table with it.
    let (text, _) = edited(&text, |f| f.remove("old"));
    assert!(!text.contains("model_aliases"), "{text}");
}

#[test]
fn a_file_without_the_table_gets_one_and_an_inline_one_is_kept_inline() {
    let spec = specs(&["a:b"]);
    let (text, _) = edited("", |f| f.set_specs("fast", &spec));
    let table: DocumentMut = text.parse().unwrap();
    assert_eq!(table["model_aliases"]["fast"].as_str(), Some("a:b"));
    let (inline, _) = edited("model_aliases = { old = \"c:d\" }\n", |f| {
        f.set_specs("fast", &spec)
    });
    assert!(inline.starts_with("model_aliases = {"), "{inline}");
    assert_eq!(
        edited("x = 1\n", |f| f.remove("gone")),
        ("x = 1\n".to_string(), false)
    );
    assert!(matches!(
        AliasFile::parse("model_aliases = 3\n"),
        Err(AliasFileError::NotATable)
    ));
    assert!(matches!(
        AliasFile::parse("not toml = = 1"),
        Err(AliasFileError::NotToml { .. })
    ));
}

/// A selector is written as the inline table the setting reads back: the
/// family, and the tier only when it names one.
#[test]
fn a_selector_is_written_as_family_and_tier() {
    let carbon = ModelSelector::new("google").with_tier("carbon");
    let (text, had) = edited("[model_aliases]\nold = \"a:b\"\n", |f| {
        f.set_selector("carbon", &carbon)
    });
    assert!(!had);
    let table: DocumentMut = text.parse().unwrap();
    let written = table["model_aliases"]["carbon"].as_inline_table().unwrap();
    assert_eq!(
        written.get("family").and_then(|v| v.as_str()),
        Some("google")
    );
    assert_eq!(written.get("tier").and_then(|v| v.as_str()), Some("carbon"));
    let (text, _) = edited(&text, |f| {
        f.set_selector("grok", &ModelSelector::new("x-ai"))
    });
    let table: DocumentMut = text.parse().unwrap();
    let grok = table["model_aliases"]["grok"].as_inline_table().unwrap();
    assert!(grok.get("tier").is_none());
}

#[tokio::test]
async fn it_is_read_and_written_through_the_fs_its_dir_made() {
    let fs = MemFs::new();
    let path = Path::new("/home/me/.config/haest/config.toml");
    let mut file = AliasFile::read(&fs, path).await.unwrap();
    assert!(!file.contains("fast"));
    file.set_specs("fast", &specs(&["a:b"]));
    file.write(&fs, path).await.unwrap();
    let back = AliasFile::read(&fs, path).await.unwrap();
    assert!(back.contains("fast"));
}
