//! `/alias` and `/unalias`: the model aliases shown, and the user's own set
//! or taken away, for every agent of the conversation at once and in the
//! user's config.toml (`[model_aliases]`), so the next run has them too.

use std::path::{Path, PathBuf};

use haest_core::{
    error::report,
    fs::{Fs, ensure_dir, read_text_if_present},
};
use haest_providers::{ModelAliases, ResolvedAliases};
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
        Ok((path, _)) => rt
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
        Ok((path, true)) => rt.hooks().info(&format!(
            "Alias \"{name}\" taken away, and from {}.",
            path.display()
        )),
        Ok((path, false)) => rt.hooks().warn(&format!(
            "Alias \"{name}\" taken away for this conversation; {} does not set it, so whatever does (a project's .haest/config.toml, HAEST_MODEL_ALIASES, --model-aliases) brings it back next run.",
            path.display()
        )),
        Err(e) => rt.hooks().warn(&format!(
            "Alias \"{name}\" taken away for this conversation only, not saved: {e}"
        )),
    }
}

/// What `name` runs on now, on the provider main is on where it serves it.
fn now<U: Ui>(rt: &Runtime<U>, name: &str) -> String {
    let models = rt.agent().deps().shared().models();
    match ModelAliases::runs_on(models.as_ref(), name, Some(rt.agent().model_spec())) {
        Ok(spec) => spec,
        Err(e) => format!("- {}", report(&e)),
    }
}

/// Every alias, a line each: what it runs on now, `(yours)` for one the
/// user set.
fn listed<U: Ui>(rt: &Runtime<U>) -> String {
    let resolved = resolved(rt);
    format!("Model aliases, and what each runs on now:\n{resolved}")
}

/// Every alias, by name, with what it runs on now (what `/model <name>`
/// switches to), on the provider main is on where it serves it.
pub(crate) fn resolved<U: Ui>(rt: &Runtime<U>) -> ResolvedAliases {
    let models = rt.agent().deps().shared().models();
    (rt.model_aliases()).resolved(models.as_ref(), Some(rt.agent().model_spec()))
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

/// `name` set to `specs` (None: taken away) in the user's config.toml
/// the host named ([`with_alias_file`](crate::RuntimeInputs::with_alias_file)),
/// everything else in it kept as written; the file's path, and whether it
/// had `name` before.
async fn save<U: Ui>(
    rt: &Runtime<U>,
    name: &str,
    specs: Option<&[String]>,
) -> Result<(PathBuf, bool), String> {
    let path = (rt.alias_file.clone()).ok_or("this host keeps no config file for them")?;
    let had = write_alias(rt.fs.as_ref(), &path, name, specs).await?;
    Ok((path, had))
}

async fn write_alias(
    fs: &dyn Fs,
    path: &Path,
    name: &str,
    specs: Option<&[String]>,
) -> Result<bool, String> {
    let shown = path.display();
    let text = read_text_if_present(fs, path)
        .await
        .map_err(|e| format!("cannot read {shown}: {e}"))?;
    let (text, had) = with_alias(text.as_deref().unwrap_or(""), name, specs)
        .map_err(|e| format!("{shown}: {e}"))?;
    if let Some(dir) = path.parent() {
        ensure_dir(fs, dir)
            .await
            .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    fs.write_whole(path, text.as_bytes())
        .await
        .map_err(|e| format!("cannot write {shown}: {e}"))?;
    Ok(had)
}

/// `config` (a config.toml's text) with `[model_aliases]`'s `name` set to
/// `specs` (one spec as a string, more as a list) or, for None, taken
/// away (with the table, when it was the last); every other line kept as
/// written. Whether it had `name` before.
fn with_alias(
    config: &str,
    name: &str,
    specs: Option<&[String]>,
) -> Result<(String, bool), String> {
    let mut doc: DocumentMut = config
        .parse()
        .map_err(|e: toml_edit::TomlError| e.message().to_owned())?;
    let entry = match specs {
        None => None,
        Some([one]) => Some(value(one.as_str())),
        Some(many) => Some(value(many.iter().map(String::as_str).collect::<Array>())),
    };
    let had = match (doc.get_mut("model_aliases"), entry) {
        (None, None) => false,
        (None, Some(entry)) => {
            let mut table = Table::new();
            table.insert(name, entry);
            doc.insert("model_aliases", Item::Table(table));
            false
        }
        (Some(item), entry) => {
            let table = item
                .as_table_like_mut()
                .ok_or("model_aliases is not a table")?;
            let had = match entry {
                Some(entry) => table.insert(name, entry).is_some(),
                None => table.remove(name).is_some(),
            };
            if table.is_empty() {
                doc.remove("model_aliases");
            }
            had
        }
    };
    Ok((doc.to_string(), had))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_alias_is_written_into_the_users_table_and_the_rest_is_kept() {
        let config =
            "# mine\nmodel = \"haiku\" # the cheap one\n\n[model_aliases]\nold = \"a:b\"\n";
        let one = ["anthropic:claude-haiku-5-5".to_string()];
        let (text, had) = with_alias(config, "fast", Some(&one)).unwrap();
        assert!(!had);
        assert!(
            text.starts_with("# mine\nmodel = \"haiku\" # the cheap one\n"),
            "{text}"
        );
        let table: DocumentMut = text.parse().unwrap();
        let aliases = table["model_aliases"].as_table().unwrap();
        assert_eq!(aliases["fast"].as_str(), Some("anthropic:claude-haiku-5-5"));
        assert_eq!(aliases["old"].as_str(), Some("a:b"));
        let two = ["a:x".to_string(), "b:y".to_string()];
        let (text, had) = with_alias(&text, "fast", Some(&two)).unwrap();
        assert!(had);
        let table: DocumentMut = text.parse().unwrap();
        let list = table["model_aliases"]["fast"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        let (text, had) = with_alias(&text, "fast", None).unwrap();
        assert!(had);
        let table: DocumentMut = text.parse().unwrap();
        assert!(table["model_aliases"].get("fast").is_none());
        assert_eq!(table["model"].as_str(), Some("haiku"));
        // The last one taken away takes its table with it.
        let (text, _) = with_alias(&text, "old", None).unwrap();
        assert!(!text.contains("model_aliases"), "{text}");
    }

    #[test]
    fn a_file_without_the_table_gets_one_and_an_inline_one_is_kept_inline() {
        let spec = ["a:b".to_string()];
        let (text, _) = with_alias("", "fast", Some(&spec)).unwrap();
        let table: DocumentMut = text.parse().unwrap();
        assert_eq!(table["model_aliases"]["fast"].as_str(), Some("a:b"));
        let (inline, _) =
            with_alias("model_aliases = { old = \"c:d\" }\n", "fast", Some(&spec)).unwrap();
        assert!(inline.starts_with("model_aliases = {"), "{inline}");
        let gone = with_alias("x = 1\n", "gone", None).unwrap();
        assert_eq!(gone, ("x = 1\n".to_string(), false));
        assert!(with_alias("model_aliases = 3\n", "fast", Some(&spec)).is_err());
        assert!(with_alias("not toml = = 1", "fast", Some(&spec)).is_err());
    }
}
