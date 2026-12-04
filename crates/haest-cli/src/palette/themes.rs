//! The themes haest draws in, by name: bat's 32, embedded, and the
//! human's own `.tmTheme` files in `<config dir>/themes/`, each named by its
//! file name. A name is looked up in any case, its spaces and punctuation
//! ignored: `catppuccin-mocha`, `Catppuccin Mocha` and `CATPPUCCIN_MOCHA`
//! are one theme. A file of the human's named as one of bat's takes its
//! place.

use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, PoisonError},
};

use anyhow::Context;
use haest::{config::Config, settings::Settings};
use syntect::highlighting::{Theme, ThemeSet};
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

use super::{Palette, Terminal};
use crate::{place, render::inert};

/// The theme haest draws in unless told otherwise: the terminal's own
/// colors.
pub(crate) const DEFAULT: &str = Config::DEFAULT_THEME;

/// The largest theme file read: a `.tmTheme` is a few dozen kilobytes.
const LARGEST: u64 = 4 * 1024 * 1024;

/// bat's themes, each read in full only once it is drawn in.
static EMBEDDED: LazyLock<EmbeddedLazyThemeSet> = LazyLock::new(two_face::theme::extra);

/// The human's themes read so far, by file, each kept for the run: a
/// palette's rules borrow their theme for as long as haest draws in it. A
/// file is read once; an edit to it shows after a restart.
static MINE: LazyLock<Mutex<HashMap<PathBuf, &'static Theme>>> = LazyLock::new(Mutex::default);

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
/// not there holds none) by name, made [`inert`], a file named as one of
/// bat's in its place. A file whose name is not UTF-8, or has no letter or
/// digit in it (no setting could name it), is left out.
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
        if key(name).is_empty() {
            continue;
        }
        let listed = Listed {
            name: inert(name).into_owned(),
            source: Source::File(path.clone()),
        };
        match out.iter_mut().find(|l| key(&l.name) == key(name)) {
            Some(same) => *same = listed,
            None => out.push(listed),
        }
    }
    out
}

/// What a theme draws on, which `/theme` lists it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ground {
    /// No background of its own: the terminal's colors (`ansi`, `base16`).
    Terminal,
    Dark,
    Light,
    /// A file of the human's that cannot be read: picking it says why.
    Unread,
}

/// `list` grouped by what each theme draws on, in the order `/theme`
/// shows them: the terminal's own colors, then the themes on the
/// terminal's side (`light` or dark), then the other side's, then any
/// file that cannot be read. Each group keeps `list`'s order; an empty one
/// is left out. A file of the human's is read to know its side, once for
/// the run ([`load`]).
pub(crate) fn grouped(list: Vec<Listed>, home: &Path, light: bool) -> Vec<(Ground, Vec<Listed>)> {
    let (ours, theirs) = if light {
        (Ground::Light, Ground::Dark)
    } else {
        (Ground::Dark, Ground::Light)
    };
    let order = [Ground::Terminal, ours, theirs, Ground::Unread];
    let mut groups: Vec<(Ground, Vec<Listed>)> = order.map(|g| (g, Vec::new())).into();
    for listed in list {
        let ground = match load(&listed, home).map(super::derive::on_dark) {
            Ok(None) => Ground::Terminal,
            Ok(Some(true)) => Ground::Dark,
            Ok(Some(false)) => Ground::Light,
            Err(_) => Ground::Unread,
        };
        if let Some((_, group)) = groups.iter_mut().find(|(g, _)| *g == ground) {
            group.push(listed);
        }
    }
    groups.retain(|(_, group)| !group.is_empty());
    groups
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

/// A name as it is looked up: its letters and digits, in lower case
/// (lowered first, as [`slug`] does, so a slug finds its theme).
fn key(name: &str) -> String {
    name.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// A theme's name as a setting spells it: lower case, each run of anything
/// but letters and digits one `-` (`Solarized (dark)` is `solarized-dark`,
/// `My Theme` is `my-theme`). [`find`] finds the theme by it.
pub(crate) fn slug(name: &str) -> String {
    let lower: String = name.chars().flat_map(char::to_lowercase).collect();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.join("-")
}

/// bat's theme `name`.
pub(super) fn embedded(name: EmbeddedThemeName) -> &'static Theme {
    EMBEDDED.get(name)
}

/// `listed`'s theme, a file of the human's read once for the run.
///
/// # Errors
///
/// When its file cannot be read, is larger than 4 MiB, or is not a theme:
/// an error that names the file (under `home` as `~`), then why.
pub(crate) fn load(listed: &Listed, home: &Path) -> anyhow::Result<&'static Theme> {
    let path = match &listed.source {
        Source::Bat(name) => return Ok(embedded(*name)),
        Source::File(path) => path,
    };
    let mut mine = MINE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(theme) = mine.get(path) {
        return Ok(theme);
    }
    let theme = read(path).with_context(|| {
        let file = place::shown(path, home);
        format!("{file} is not a theme haest can read")
    })?;
    let theme: &'static Theme = Box::leak(Box::new(theme));
    mine.insert(path.clone(), theme);
    Ok(theme)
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

/// From now on haest draws in the palette the `theme` setting (`name`)
/// names, the human's own themes in `settings`' config dir; the one
/// warning that says why when it cannot, and haest draws in [`DEFAULT`].
/// Called where haest draws in color (`Renderer::draws_color`, the answer
/// on stdout included); elsewhere no theme is read. It sets the colors; the
/// terminal is queried its background ([`Terminal::queried`]) only where
/// stderr is the terminal drawn on (`background.rs`, `drawn_on`), so with
/// stderr elsewhere its side is `COLORFGBG`'s or unknown.
pub(crate) fn install(name: &str, settings: &Settings) -> Option<String> {
    let dir = themes_dir(&settings.config_dir);
    let (palette, note) = chosen(name, &dir, &settings.home, Terminal::queried());
    super::set(palette);
    note
}

/// The palette the `theme` setting (`name`) names, on `terminal`, the
/// human's own themes in `dir`, `home` the home dir. One that cannot be
/// drawn in gives [`DEFAULT`]'s, and the one warning that says why.
pub(super) fn chosen(
    name: &str,
    dir: &Path,
    home: &Path,
    terminal: Terminal,
) -> (Palette, Option<String>) {
    let listed = list(dir);
    let fallback = |why: String| {
        let ansi = Palette::ansi(terminal);
        let note = format!("theme = \"{name}\": {why}, so haest draws in {DEFAULT}");
        (ansi, Some(note))
    };
    let Some(theme) = find(&listed, name) else {
        let mine = place::shown(dir, home);
        return fallback(format!(
            "no such theme (/theme lists them; add your own as .tmTheme files in {mine})"
        ));
    };
    match load(theme, home) {
        Ok(loaded) => (Palette::of(&theme.name, loaded, terminal), None),
        Err(e) => fallback(format!("{e:#}")),
    }
}
