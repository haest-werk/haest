//! `/theme`: the colors haest draws in, picked on the spot (PLAN D86). It
//! lists the themes (`/theme <name>` skips the list until a name names no
//! theme), and each one picked is drawn in at once, with a sample of an
//! exchange in it, until the human keeps what shows (Enter) or goes back
//! to what was (Ctrl+D or Ctrl+C).
//! The pick lasts for this run: haest never writes the human's config file,
//! so it says the line that keeps it there.
//!
//! The terminal's own command: the conversation never hears of it. No turn
//! starts while it asks.

use std::{path::Path, sync::Arc};

use haest::runtime::Ui;

use crate::{
    palette::{self, Listed, Palette, Terminal},
    place,
    run::Session,
    term::TermUi,
};

/// The command's name.
pub(super) const THEME: &str = "theme";

/// What follows `/theme` on `line`, trimmed ("" for nothing), when `line`
/// is that command.
pub(super) fn command(line: &str) -> Option<&str> {
    let rest = line.trim().strip_prefix('/')?.strip_prefix(THEME)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// What a line typed at the picker asks for.
#[derive(Debug, PartialEq, Eq)]
enum Pick<'a> {
    /// Enter alone: what shows stays.
    Keep,
    /// A theme, by its number in the list or by its name.
    Theme(&'a Listed),
    /// No theme has that number or name.
    Unknown,
}

/// `line`'s pick from `list`: a number counts from 1, and a name that is a
/// number (`1337`) is its name when no theme has that number.
fn pick<'a>(list: &'a [Listed], line: &str) -> Pick<'a> {
    let line = line.trim();
    if line.is_empty() {
        return Pick::Keep;
    }
    let numbered = line
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| list.get(i));
    numbered
        .or_else(|| palette::find(list, line))
        .map_or(Pick::Unknown, Pick::Theme)
}

/// `/theme`, `name` what followed it: until the human keeps a theme or goes
/// back to the one haest drew in before. The list shows first, or, after
/// `/theme <name>`, once a pick names no theme.
///
/// # Errors
///
/// When the conversation ended.
pub(super) async fn theme(session: &Session, ui: &TermUi, name: &str) -> anyhow::Result<()> {
    let _hold = session.hold().await?;
    let (config_dir, home) = session
        .with(|rt| {
            let settings = rt.hooks().settings();
            let dirs = (settings.config_dir.clone(), settings.home.clone());
            Box::pin(async move { dirs })
        })
        .await?;
    let dir = palette::themes_dir(&config_dir);
    let groups = palette::grouped(palette::list(&dir), &home, Terminal::here().light());
    // Numbered as they are shown.
    let list: Vec<Listed> = groups.iter().flat_map(|(_, group)| group.clone()).collect();
    let mine = place::shown(&dir, &home);
    let before = palette::current();
    let show_list = || {
        ui.term
            .lock()
            .unwrap()
            .themes(&groups, before.name(), &mine)
    };
    if !ui.term.lock().unwrap().shows_color() {
        ui.info("No color shows here (NO_COLOR is set, or stderr is no terminal): a theme picked counts, but its colors show only where color does.");
    }
    let mut next = Some(name.to_owned()).filter(|n| !n.is_empty());
    let mut listed = next.is_none();
    if listed {
        show_list();
    }
    // The theme on show, once one is.
    let mut shown: Option<String> = None;
    loop {
        let line = if let Some(line) = next.take() {
            line
        } else if let Some(line) = ui
            .line(
                &question(list.len(), before.name(), shown.as_deref()),
                false,
                // Back while the question is up: the pane draws its prompt
                // the moment it is over, and never in the theme left.
                |line| {
                    if line.is_none() {
                        back(ui, before.clone(), shown.is_some());
                    }
                },
            )
            .await
        {
            line
        } else {
            return Ok(());
        };
        match pick(&list, &line) {
            Pick::Keep => {
                if let Some(name) = shown.filter(|n| n != before.name()) {
                    ui.info(&kept(&name, &config_dir, &home));
                }
                return Ok(());
            }
            Pick::Unknown => {
                if !listed {
                    show_list();
                    listed = true;
                }
                ui.warn(&format!(
                    "No theme is {}: type a number from the list, or a name.",
                    line.trim()
                ));
            }
            Pick::Theme(theme) => shown = try_on(ui, theme, &home).or(shown),
        }
    }
}

/// haest draws in `theme` from now on, and shows its sample: its name.
/// None, and a warning, when its file (`home` the home dir) cannot be
/// read.
fn try_on(ui: &TermUi, theme: &Listed, home: &Path) -> Option<String> {
    let loaded = palette::load(theme, home)
        .inspect_err(|e| ui.warn(&format!("{e:#}.")))
        .ok()?;
    palette::set(Palette::of(&theme.name, loaded, Terminal::here()));
    ui.term.lock().unwrap().sample();
    Some(theme.name.clone())
}

/// Ctrl+D or Ctrl+C at the picker: haest draws in `before` again, and says
/// so when it showed another (`shown`).
fn back(ui: &TermUi, before: Arc<Palette>, shown: bool) {
    if shown {
        let said = format!("Back to {}.", before.name());
        palette::set(before);
        ui.info(&said);
    }
}

/// What the picker asks, one line: the numbers of the `listed` themes it
/// takes (the list may have scrolled away), what Enter keeps and, once a
/// theme is on show (`shown`), that Ctrl+D goes back to `before`, the
/// theme haest drew in when it opened (Ctrl+C does too).
fn question(listed: usize, before: &str, shown: Option<&str>) -> String {
    match shown {
        None => format!("Theme 1-{listed} or a name · Enter keeps {before}: "),
        Some(shown) => {
            format!("1-{listed} or a name · Enter keeps {shown} · Ctrl+D back to {before}: ")
        }
    }
}

/// What the human is told once they keep `name`, a theme other than the
/// one haest opened in: how to keep it past this run, since haest writes no
/// config file. The setting spells the name as a setting can
/// ([`palette::slug`]); the config file is under `home` as `~`.
fn kept(name: &str, config_dir: &Path, home: &Path) -> String {
    let file = place::shown(&config_dir.join("config.toml"), home);
    let setting = palette::slug(name);
    format!(
        "Drawing in {name} until haest exits; to keep it, add theme = \"{setting}\" to {file}, or set HAEST_THEME={setting}."
    )
}

#[cfg(test)]
mod tests;
