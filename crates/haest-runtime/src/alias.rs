//! `/alias` and `/unalias`: the model aliases shown, and the user's own set
//! or taken away, for every agent of the conversation at once and in the
//! user's config.toml (`[model_aliases]`), so the next run has them too.

use std::path::{Path, PathBuf};

use haest_core::{
    error::report,
    fs::{Fs, ensure_dir, read_text_if_present},
};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::{Runtime, Ui};

/// What `/alias` with a bad line says.
const USAGE: &str = "Usage: /alias (list them), /alias <name> (show one), /alias <name> <provider:model> [<provider:model> ...] (set one, best first)";

/// `/alias`: every alias and what it runs on now; `/alias <name>`: one and
/// its specs; `/alias <name> <spec>...`: set it, and save it.
pub(crate) async fn alias<U: Ui>(rt: &Runtime<U>, args: &str) {
    let mut words = args.split_whitespace();
    let Some(name) = words.next() else {
        return rt.hooks().info(&listed(rt));
    };
    let specs: Vec<String> = words.map(str::to_owned).collect();
    if specs.is_empty() {
        return match rt.model_aliases().alias(name) {
            Some(_) => rt.hooks().info(&shown(rt, name)),
            None => rt.hooks().error(&format!("No alias \"{name}\". {USAGE}")),
        };
    }
    if let Err(e) = rt.model_aliases().set_alias(name, specs.iter().cloned()) {
        return rt.hooks().error(&format!("Alias not set: {e}"));
    }
    let saved = save(rt, name, Some(&specs)).await;
    let now = shown(rt, name);
    match saved {
        Ok(path) => rt
            .hooks()
            .info(&format!("{now}\nSaved in {}.", path.display())),
        Err(e) => rt
            .hooks()
            .warn(&format!("{now}\nSet for this conversation, not saved: {e}")),
    }
}

/// `/unalias <name>`: the user's alias taken away, here and in config.toml
/// (one of haest's of that name shows again).
pub(crate) async fn unalias<U: Ui>(rt: &Runtime<U>, args: &str) {
    let name = args.trim();
    if name.is_empty() {
        return rt
            .hooks()
            .error("Usage: /unalias <name>: takes away an alias you set.");
    }
    if !rt.model_aliases().remove_alias(name) {
        return rt
            .hooks()
            .error(&format!("No alias \"{name}\" of yours to take away."));
    }
    match save(rt, name, None).await {
        Ok(path) => rt.hooks().info(&format!(
            "Alias \"{name}\" taken away, and from {}.",
            path.display()
        )),
        Err(e) => rt.hooks().warn(&format!(
            "Alias \"{name}\" taken away for this conversation; your config still has it: {e}"
        )),
    }
}

/// What `name` runs on now, on the provider main is on where it serves it.
fn now<U: Ui>(rt: &Runtime<U>, name: &str) -> String {
    let models = rt.agent().deps().shared().models();
    match models.model_spec_for(name, Some(rt.agent().model_spec())) {
        Ok(spec) => spec,
        Err(e) => format!("- {}", report(&e)),
    }
}

/// Every alias, a line each: what it runs on now, `(yours)` for one the
/// user set.
fn listed<U: Ui>(rt: &Runtime<U>) -> String {
    let aliases = rt.model_aliases().aliases();
    let width = aliases.iter().map(|a| a.name().len()).max().unwrap_or(0);
    let lines = aliases.iter().map(|a| {
        let yours = if a.is_user() { "  (yours)" } else { "" };
        format!("  {:<width$}  {}{yours}", a.name(), now(rt, a.name()))
    });
    let mut text = String::from("Model aliases, and what each runs on now:\n");
    text.push_str(&lines.collect::<Vec<_>>().join("\n"));
    text
}

/// One alias: what it runs on now, then every spec it may stand for.
fn shown<U: Ui>(rt: &Runtime<U>, name: &str) -> String {
    let Some(alias) = rt.model_aliases().alias(name) else {
        return format!("No alias \"{name}\".");
    };
    let whose = if alias.is_user() { "yours" } else { "haest's" };
    format!(
        "Alias \"{name}\" ({whose}): {}\n  best first: {}",
        now(rt, name),
        alias.specs().join(", ")
    )
}

/// The user's config.toml.
fn config_file<U: Ui>(rt: &Runtime<U>) -> PathBuf {
    rt.hooks().settings().config_dir.join("config.toml")
}

/// `name` set to `specs` (None: taken away) in the user's config.toml,
/// everything else in it kept as written; the file's path.
async fn save<U: Ui>(
    rt: &Runtime<U>,
    name: &str,
    specs: Option<&[String]>,
) -> Result<PathBuf, String> {
    let path = config_file(rt);
    write_alias(rt.fs.as_ref(), &path, name, specs)
        .await
        .map(|()| path)
}

async fn write_alias(
    fs: &dyn Fs,
    path: &Path,
    name: &str,
    specs: Option<&[String]>,
) -> Result<(), String> {
    let shown = path.display();
    let text = read_text_if_present(fs, path)
        .await
        .map_err(|e| format!("cannot read {shown}: {e}"))?;
    let text = with_alias(text.as_deref().unwrap_or(""), name, specs)
        .map_err(|e| format!("{shown}: {e}"))?;
    if let Some(dir) = path.parent() {
        ensure_dir(fs, dir)
            .await
            .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    fs.write_whole(path, text.as_bytes())
        .await
        .map_err(|e| format!("cannot write {shown}: {e}"))
}

/// `config` (a config.toml's text) with `[model_aliases]`'s `name` set to
/// `specs` (one spec as a string, more as a list) or, for None, taken
/// away; every other line kept as written.
fn with_alias(config: &str, name: &str, specs: Option<&[String]>) -> Result<String, String> {
    let mut doc: DocumentMut = config
        .parse()
        .map_err(|e: toml_edit::TomlError| e.message().to_owned())?;
    let entry = match specs {
        None => None,
        Some([one]) => Some(value(one.as_str())),
        Some(many) => Some(value(many.iter().map(String::as_str).collect::<Array>())),
    };
    match (doc.get_mut("model_aliases"), entry) {
        (None, None) => {}
        (None, Some(entry)) => {
            let mut table = Table::new();
            table.insert(name, entry);
            doc.insert("model_aliases", Item::Table(table));
        }
        (Some(item), entry) => {
            let table = item
                .as_table_like_mut()
                .ok_or("model_aliases is not a table")?;
            match entry {
                Some(entry) => {
                    table.insert(name, entry);
                }
                None => {
                    table.remove(name);
                }
            }
        }
    }
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_written_into_the_users_table_and_the_rest_is_kept() {
        let config =
            "# mine\nmodel = \"haiku\" # the cheap one\n\n[model_aliases]\nold = \"a:b\"\n";
        let one = ["anthropic:claude-haiku-5-5".to_string()];
        let text = with_alias(config, "fast", Some(&one)).unwrap();
        assert!(
            text.starts_with("# mine\nmodel = \"haiku\" # the cheap one\n"),
            "{text}"
        );
        let table: DocumentMut = text.parse().unwrap();
        let aliases = table["model_aliases"].as_table().unwrap();
        assert_eq!(aliases["fast"].as_str(), Some("anthropic:claude-haiku-5-5"));
        assert_eq!(aliases["old"].as_str(), Some("a:b"));
        let two = ["a:x".to_string(), "b:y".to_string()];
        let text = with_alias(&text, "fast", Some(&two)).unwrap();
        let table: DocumentMut = text.parse().unwrap();
        let list = table["model_aliases"]["fast"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        let text = with_alias(&text, "fast", None).unwrap();
        let table: DocumentMut = text.parse().unwrap();
        assert!(table["model_aliases"].get("fast").is_none());
        assert_eq!(table["model"].as_str(), Some("haiku"));
    }

    #[test]
    fn a_file_without_the_table_gets_one_and_an_inline_one_is_kept_inline() {
        let spec = ["a:b".to_string()];
        let text = with_alias("", "fast", Some(&spec)).unwrap();
        let table: DocumentMut = text.parse().unwrap();
        assert_eq!(table["model_aliases"]["fast"].as_str(), Some("a:b"));
        let inline =
            with_alias("model_aliases = { old = \"c:d\" }\n", "fast", Some(&spec)).unwrap();
        assert!(inline.starts_with("model_aliases = {"), "{inline}");
        assert_eq!(with_alias("x = 1\n", "gone", None).unwrap(), "x = 1\n");
        assert!(with_alias("model_aliases = 3\n", "fast", Some(&spec)).is_err());
        assert!(with_alias("not toml = = 1", "fast", Some(&spec)).is_err());
    }
}
