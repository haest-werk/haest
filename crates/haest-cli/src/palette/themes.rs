//! The themes haest draws in, by name: bat's 32, embedded, and the
//! human's own `.tmTheme` files in `<config dir>/themes/`, each named by its
//! file name. A name is looked up in any case, its spaces and punctuation
//! ignored: `catppuccin-mocha`, `Catppuccin Mocha` and `CATPPUCCIN_MOCHA`
//! are one theme. A file of the human's named as one of bat's takes its
//! place.

use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use anyhow::Context;
use syntect::highlighting::{Theme, ThemeSet};
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

use super::{Palette, Terminal};

/// The theme haest draws in unless told otherwise: the terminal's own
/// colors.
pub(crate) const DEFAULT: &str = "ansi";

/// The largest theme file read: a `.tmTheme` is a few dozen kilobytes.
const LARGEST: u64 = 4 * 1024 * 1024;

/// bat's themes, each read in full only once it is drawn in.
static EMBEDDED: LazyLock<EmbeddedLazyThemeSet> = LazyLock::new(two_face::theme::extra);

/// A theme `/theme` lists: its name, and where it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) name: String,
    pub(crate) source: Source,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// One of bat's, embedded.
    Bat(EmbeddedThemeName),
    /// The human's own file.
    File(PathBuf),
}

/// Where the human's own themes go: `themes` in the config dir.
pub(crate) fn themes_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("themes")
}

/// Every theme: bat's, then the human's own files in `dir` (a dir that is
/// not there holds none) by name, a file named as one of bat's in its
/// place. A file whose name is not UTF-8 is left out.
pub(crate) fn list(dir: &Path) -> Vec<Listed> {
    let bat = EmbeddedLazyThemeSet::theme_names()
        .iter()
        .map(|&name| Listed {
            name: slug(name.as_name()),
            source: Source::Bat(name),
        });
    let mut out: Vec<Listed> = bat.collect();
    for path in files(dir) {
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let listed = Listed {
            name: name.to_owned(),
            source: Source::File(path.clone()),
        };
        match out.iter_mut().find(|l| key(&l.name) == key(name)) {
            Some(same) => *same = listed,
            None => out.push(listed),
        }
    }
    out
}

/// The `.tmTheme` files in `dir`, by name; none when it cannot be read.
fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("tmtheme"))
        })
        .collect();
    files.sort();
    files
}

/// The theme `name` names in `list`: in any case, its spaces and
/// punctuation ignored.
pub(crate) fn find<'a>(list: &'a [Listed], name: &str) -> Option<&'a Listed> {
    let wanted = key(name);
    if wanted.is_empty() {
        return None;
    }
    list.iter().find(|l| key(&l.name) == wanted)
}

/// A name as it is looked up: its letters and digits, in lower case.
fn key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// bat's name for a theme as `/theme` lists it: lower case, each run of
/// anything but letters and digits one `-` (`Solarized (dark)` is
/// `solarized-dark`).
fn slug(name: &str) -> String {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.join("-")
}

/// bat's theme `name`.
pub(super) fn embedded(name: EmbeddedThemeName) -> Theme {
    EMBEDDED.get(name).clone()
}

/// `listed`'s theme.
///
/// # Errors
///
/// When its file cannot be read, is larger than 4 MiB, or is not a theme:
/// an error that names the file, then why.
pub(crate) fn load(listed: &Listed) -> anyhow::Result<Theme> {
    match &listed.source {
        Source::Bat(name) => Ok(embedded(*name)),
        Source::File(path) => {
            read(path).with_context(|| format!("{} is not a theme haest can read", path.display()))
        }
    }
}

/// The theme in the file at `path`.
fn read(path: &Path) -> anyhow::Result<Theme> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LARGEST + 1).read_to_end(&mut bytes))
        .context("cannot read it")?;
    anyhow::ensure!(bytes.len() as u64 <= LARGEST, "it is over 4 MiB");
    Ok(ThemeSet::load_from_reader(&mut Cursor::new(bytes))?)
}

/// The palette the `theme` setting (`name`) names, on `terminal`, the
/// human's own themes in `dir`. One that cannot be drawn in gives
/// [`DEFAULT`]'s, and the one warning that says why.
pub(crate) fn chosen(name: &str, dir: &Path, terminal: Terminal) -> (Palette, Option<String>) {
    let listed = list(dir);
    let fallback = |why: String| {
        let ansi = Palette::ansi(terminal);
        let note = format!("theme = \"{name}\": {why}, so haest draws in {DEFAULT}");
        (ansi, Some(note))
    };
    let Some(theme) = find(&listed, name) else {
        let mine = dir.display();
        return fallback(format!(
            "no such theme (/theme lists them; your own go in {mine} as .tmTheme files)"
        ));
    };
    match load(theme) {
        Ok(loaded) => (Palette::of(&theme.name, loaded, terminal), None),
        Err(e) => fallback(format!("{e:#}")),
    }
}
