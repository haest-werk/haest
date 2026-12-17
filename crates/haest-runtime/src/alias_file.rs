//! [`AliasFile`]: the `[model_aliases]` table of the user's config.toml,
//! edited in place. `/alias` and `/unalias` write through it, and so does
//! `haest models aliases --adopt`.

use std::{fmt, io, path::Path};

use haest_core::fs::{Fs, read_text_if_present};
use haest_providers::ModelSelector;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value, value};

/// The `[model_aliases]` table of a config.toml's text, to be edited in
/// place: every other line of the file is kept as written, comments
/// included.
///
/// A name is one alias whatever its case, as haest-providers'
/// `ModelAliases` reads them: `Opus` is the alias `opus`, and setting
/// `opus` replaces it.
///
/// It holds the whole file (keys, a broker URL, hook headers): its `Debug`
/// shows only the alias names, and nothing outside the crate shows its
/// text.
#[derive(Clone)]
pub struct AliasFile {
    doc: DocumentMut,
}

/// Why an [`AliasFile`] could not be read, edited or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AliasFileError {
    /// The file is there but could not be read.
    #[error("cannot read {}", path.display())]
    Read {
        /// The config file.
        path: std::path::PathBuf,
        /// What the read hit.
        #[source]
        source: io::Error,
    },
    /// Its text is not TOML.
    #[error("not valid TOML: {why}")]
    NotToml {
        /// Where, and what, as the TOML parser says it.
        why: String,
    },
    /// Its `model_aliases` is there but is not a table.
    #[error("model_aliases is not a table")]
    NotATable,
    /// The file, or its dir, could not be written.
    #[error("cannot write {}", path.display())]
    Write {
        /// The config file.
        path: std::path::PathBuf,
        /// What the write hit.
        #[source]
        source: io::Error,
    },
}

impl AliasFile {
    /// `config`, a config.toml's text.
    ///
    /// # Errors
    ///
    /// [`AliasFileError::NotToml`] when it is not TOML,
    /// [`AliasFileError::NotATable`] when its `model_aliases` is not a table.
    pub fn parse(config: &str) -> Result<Self, AliasFileError> {
        let doc: DocumentMut =
            config
                .parse()
                .map_err(|e: toml_edit::TomlError| AliasFileError::NotToml {
                    why: e.message().to_owned(),
                })?;
        if doc.get("model_aliases").is_some_and(|i| !i.is_table_like()) {
            return Err(AliasFileError::NotATable);
        }
        Ok(Self { doc })
    }

    /// The config.toml at `path`, read through `fs`; an empty one when
    /// there is none.
    ///
    /// # Errors
    ///
    /// [`AliasFileError::Read`] when it is there but cannot be read, else
    /// as [`parse`](Self::parse).
    pub async fn read(fs: &dyn Fs, path: &Path) -> Result<Self, AliasFileError> {
        let text = read_text_if_present(fs, path)
            .await
            .map_err(|source| AliasFileError::Read {
                path: path.to_path_buf(),
                source,
            })?;
        Self::parse(text.as_deref().unwrap_or(""))
    }

    /// Writes the text to `path` through `fs`, its dir made when missing,
    /// on the disk by the whole write that reaches storage before it
    /// returns ([`Fs::write_whole_synced`]): a crash never leaves the
    /// user's config.toml empty or cut short.
    ///
    /// # Errors
    ///
    /// [`AliasFileError::Write`] when the dir or the file cannot be written.
    pub async fn write(&self, fs: &dyn Fs, path: &Path) -> Result<(), AliasFileError> {
        let failed = |source| AliasFileError::Write {
            path: path.to_path_buf(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs.create_dir_all(dir).await.map_err(failed)?;
        }
        fs.write_whole_synced(path, self.text().as_bytes())
            .await
            .map_err(failed)
    }

    /// Whether `[model_aliases]` sets `name`, in any case.
    pub fn contains(&self, name: &str) -> bool {
        let table = self.doc.get("model_aliases").and_then(Item::as_table_like);
        table.is_some_and(|t| !same_name(t, name).is_empty())
    }

    /// Sets `name` to `specs`: one spec as a string, more as a list, best
    /// first. Whether it had `name` before, in any case (that one goes).
    pub fn set_specs(&mut self, name: &str, specs: &[String]) -> bool {
        let entry = match specs {
            [one] => value(one.as_str()),
            many => value(many.iter().map(String::as_str).collect::<Array>()),
        };
        self.insert(name, entry)
    }

    /// Sets `name` to `{ family = "...", tier = "..." }`. Whether it had
    /// `name` before, in any case (that one goes).
    pub fn set_selector(&mut self, name: &str, selector: &ModelSelector) -> bool {
        let mut entry = InlineTable::new();
        entry.insert("family", selector.family().into());
        if let Some(tier) = selector.tier() {
            entry.insert("tier", tier.into());
        }
        self.insert(name, value(Value::InlineTable(entry)))
    }

    /// Takes `name` away, in any case, and the table with it when it was
    /// the last. Whether it had `name`.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(table) = self.table() else {
            return false;
        };
        let had = take_same_name(table, name);
        if table.is_empty() {
            self.doc.remove("model_aliases");
        }
        had
    }

    /// The file's text, as [`write`](Self::write) puts it.
    pub(crate) fn text(&self) -> String {
        self.doc.to_string()
    }

    fn insert(&mut self, name: &str, entry: Item) -> bool {
        if self.table().is_none() {
            self.doc.insert("model_aliases", Item::Table(Table::new()));
        }
        let table = self.table().expect("model_aliases was made a table above");
        // The name as given keeps its line; another spelling of it goes.
        let others: Vec<String> = (same_name(table, name).into_iter())
            .filter(|key| key != name)
            .collect();
        others.iter().for_each(|key| _ = table.remove(key));
        table.insert(name, entry).is_some() || !others.is_empty()
    }

    /// `[model_aliases]`, when there is one (a table, as [`parse`](Self::parse) checked).
    fn table(&mut self) -> Option<&mut dyn TableLike> {
        self.doc
            .get_mut("model_aliases")
            .and_then(Item::as_table_like_mut)
    }

    fn names(&self) -> Vec<String> {
        let table = self.doc.get("model_aliases").and_then(Item::as_table_like);
        table.map_or_else(Vec::new, |t| t.iter().map(|(k, _)| k.to_owned()).collect())
    }
}

/// The keys of `table` that are `name` in any case.
fn same_name(table: &dyn TableLike, name: &str) -> Vec<String> {
    (table.iter())
        .map(|(key, _)| key)
        .filter(|key| key.eq_ignore_ascii_case(name))
        .map(str::to_owned)
        .collect()
}

/// Takes every key of `table` that is `name` in any case; whether there was one.
fn take_same_name(table: &mut dyn TableLike, name: &str) -> bool {
    let keys = same_name(table, name);
    keys.iter().for_each(|key| _ = table.remove(key));
    !keys.is_empty()
}

/// Only the alias names: the rest of the file may hold keys and tokens.
impl fmt::Debug for AliasFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AliasFile")
            .field("model_aliases", &self.names())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
