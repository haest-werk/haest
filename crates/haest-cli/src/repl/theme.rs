//! `/theme`: the colors haest draws in, picked on the spot (PLAN D86). It
//! lists the themes (`/theme <name>` skips the list), and each one picked
//! is drawn in at once, with a sample of an exchange in it, until the human
//! keeps what shows (Enter) or goes back to what was (Ctrl+D or Ctrl+C).
//! The pick lasts for this run: haest never writes the human's config file,
//! so it says the line that keeps it there.
//!
//! The terminal's own command: the conversation never hears of it. No turn
//! starts while it asks.

use std::path::Path;

use haest::runtime::Ui;

use crate::{
    palette::{self, Listed, Palette, Terminal},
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
/// back to the one haest drew in before.
///
/// # Errors
///
/// When the conversation ended.
pub(super) async fn theme(session: &Session, ui: &TermUi, name: &str) -> anyhow::Result<()> {
    let _hold = session.hold().await?;
    let config_dir = session
        .with(|rt| {
            let dir = rt.hooks().settings().config_dir.clone();
            Box::pin(async move { dir })
        })
        .await?;
    let mine = palette::themes_dir(&config_dir);
    let list = palette::list(&mine);
    let before = palette::current();
    if !ui.term.lock().unwrap().shows_color() {
        ui.info("No color shows here (NO_COLOR is set, or stderr is no terminal): a theme picked counts, but its colors show only where color does.");
    }
    let mut next = Some(name.to_owned()).filter(|n| !n.is_empty());
    if next.is_none() {
        ui.term.lock().unwrap().themes(&list, before.name(), &mine);
    }
    // The theme on show, once one is.
    let mut shown: Option<String> = None;
    loop {
        let line = match next.take() {
            Some(line) => line,
            None => match ui
                .line(&question(before.name(), shown.as_deref()), false)
                .await
            {
                Some(line) => line,
                None => {
                    if shown.is_some() {
                        palette::set(Palette::clone(&before));
                        ui.info(&format!("Back to {}.", before.name()));
                    }
                    return Ok(());
                }
            },
        };
        match pick(&list, &line) {
            Pick::Keep => {
                if let Some(name) = shown {
                    ui.info(&kept(&name, &config_dir));
                }
                return Ok(());
            }
            Pick::Unknown => ui.warn(&format!(
                "No theme is {}: type a number from the list, or a name.",
                line.trim()
            )),
            Pick::Theme(theme) => match palette::load(theme) {
                Ok(loaded) => {
                    palette::set(Palette::of(&theme.name, loaded, Terminal::here()));
                    ui.term.lock().unwrap().sample();
                    shown = Some(theme.name.clone());
                }
                Err(e) => ui.warn(&format!("{e:#}.")),
            },
        }
    }
}

/// What the picker asks: `before` is the theme haest drew in when it
/// opened, `shown` the one it shows now.
fn question(before: &str, shown: Option<&str>) -> String {
    match shown {
        None => format!("Theme, by its number or name (Enter keeps {before}): "),
        Some(shown) => format!(
            "Enter keeps {shown}; another number or name shows that one; Ctrl+D goes back to {before}: "
        ),
    }
}

/// What the human is told once they keep `name`: how to keep it past this
/// run, since haest writes no config file.
fn kept(name: &str, config_dir: &Path) -> String {
    let file = config_dir.join("config.toml");
    format!(
        "Drawing in {name} until haest exits. haest never writes your config file; to keep {name}, add theme = \"{name}\" to {}, or set HAEST_THEME={name}.",
        file.display()
    )
}

#[cfg(test)]
mod tests;
