//! What a theme makes of the palette: the terminal's own colors from
//! `ansi`, a theme's own colors from a theme with a background, tints on
//! the theme's side of light and dark, and nothing deeper than the terminal
//! takes. Never which color: that is the theme's.

use std::path::Path;

use syntect::highlighting::Color as ThemeColor;
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

use super::{
    rgb::{Rgb, hue, luminance},
    themes::{Source, chosen, embedded},
    *,
};

const FULL: Terminal = Terminal {
    full: true,
    light: false,
};
const DEEP_256: Terminal = Terminal {
    full: false,
    light: false,
};

fn of(name: EmbeddedThemeName, terminal: Terminal) -> Palette {
    Palette::of(name.as_name(), embedded(name), terminal)
}

/// Every one of bat's themes with a background of its own, with it.
fn own_backgrounds() -> Vec<(EmbeddedThemeName, Rgb)> {
    EmbeddedLazyThemeSet::theme_names()
        .iter()
        .filter_map(|&name| {
            let bg = embedded(name).settings.background.filter(|c| c.a > 1)?;
            Some((name, (bg.r, bg.g, bg.b)))
        })
        .collect()
}

fn rgb_of(c: Color) -> Rgb {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        other => panic!("not 24-bit: {other:?}"),
    }
}

/// Every color a palette draws in, its tints included.
fn every_color(p: &Palette) -> Vec<Color> {
    let Bar { on: bar, text } = p.bar;
    let mut all = vec![p.accent, p.success, p.error, p.warning, bar];
    all.extend(text);
    for change in [p.removed, p.added] {
        all.extend([change.sign, change.row, change.word]);
    }
    all
}

/// 24-bit only where the terminal says it takes it; light tints only
/// where it says its background is light.
#[test]
fn the_terminal_says_how_deep_and_how_light() {
    let of = |vars: &[(&str, &str)]| {
        Terminal::of(|name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned())
        })
    };
    let t = |full, light| Terminal { full, light };
    assert_eq!(of(&[]), t(false, false));
    assert_eq!(of(&[("COLORTERM", "truecolor")]), t(true, false));
    assert_eq!(of(&[("COLORFGBG", "0;15")]), t(false, true));
    assert_eq!(
        of(&[("COLORTERM", "24bit"), ("COLORFGBG", "0;default;7")]),
        t(true, true)
    );
    assert_eq!(of(&[("COLORFGBG", "15;0")]), t(false, false));
}

/// `ansi` draws in the terminal's own colors, its tints as the terminal
/// says, the bar's text the terminal's.
#[test]
fn ansi_is_the_terminals_own_colors() {
    for terminal in [
        FULL,
        DEEP_256,
        Terminal {
            full: true,
            light: true,
        },
    ] {
        let p = of(EmbeddedThemeName::Ansi, terminal);
        let named = [p.accent, p.success, p.error, p.warning];
        assert_eq!(
            named,
            [Color::Cyan, Color::Green, Color::Red, Color::Yellow]
        );
        assert_eq!(p.bar.text, None);
        let tints = Tints::of(!terminal.light, terminal.full);
        assert_eq!(p.removed.row, tints.removed);
        assert_eq!(p.added.word, tints.added_word);
        assert_eq!(p.bar.on, tints.bar);
    }
}

/// A theme with a background of its own sets every color from its own:
/// none is one of the terminal's, and each role reads as its hue.
#[test]
fn a_theme_of_its_own_sets_every_role_in_its_colors() {
    for name in [
        EmbeddedThemeName::Dracula,
        EmbeddedThemeName::CatppuccinMocha,
        EmbeddedThemeName::Github,
        EmbeddedThemeName::SolarizedDark,
    ] {
        let p = of(name, FULL);
        let hue = |c: Color| hue(rgb_of(c)).0;
        let near = |h: f32, at: f32, by: f32| (h - at).abs().min(360.0 - (h - at).abs()) <= by;
        assert!(near(hue(p.error), 0.0, 30.0), "{name:?}: {p:?}");
        assert!(near(hue(p.success), 110.0, 55.0), "{name:?}: {p:?}");
        assert!(every_color(&p).iter().all(|c| matches!(c, Color::Rgb(..))));
    }
}

/// A light theme never gets dark tints, nor a dark one light tints: a
/// diff's rows and the bar are on the theme's side, 24-bit or not.
#[test]
fn a_light_theme_never_gets_dark_tints() {
    let themes = own_backgrounds();
    assert!(themes.len() > 20, "{themes:?}");
    for (name, bg) in themes {
        let light = luminance(bg) >= 0.5;
        let p = of(name, FULL);
        let tints = [p.removed.row, p.removed.word, p.added.row, p.added.word];
        for tint in tints.into_iter().chain([p.bar.on]) {
            let tint_light = luminance(rgb_of(tint)) >= 0.5;
            assert_eq!(tint_light, light, "{name:?}: {tint:?} on {bg:?}");
        }
        let p = of(name, DEEP_256);
        let side = Tints::of(!light, false);
        assert_eq!((p.removed.row, p.added.row), (side.removed, side.added));
    }
}

/// On a terminal that takes no 24-bit color, nothing is drawn in one: a
/// theme's own colors are the 256-color palette's.
#[test]
fn without_24_bit_a_theme_is_drawn_in_256_colors() {
    for (name, _) in own_backgrounds() {
        let p = of(name, DEEP_256);
        let deep = every_color(&p);
        assert!(
            !deep.iter().any(|c| matches!(c, Color::Rgb(..))),
            "{name:?}: {p:?}"
        );
    }
    let dracula = of(EmbeddedThemeName::Dracula, DEEP_256);
    let pink = ThemeColor {
        r: 0xff,
        g: 0x79,
        b: 0xc6,
        a: 0xff,
    };
    assert_eq!(dracula.syntax.color(pink), Some(Color::Indexed(212)));
    let full = of(EmbeddedThemeName::Dracula, FULL);
    assert_eq!(full.syntax.color(pink), Some(Color::Rgb(0xff, 0x79, 0xc6)));
}

/// bat's convention: alpha 0 names one of the terminal's colors by its
/// number, alpha 1 is the terminal's default.
#[test]
fn a_theme_names_the_terminals_colors_as_bat_does() {
    let syntax = of(EmbeddedThemeName::Ansi, FULL).syntax;
    let c = |r, a| ThemeColor { r, g: 0, b: 0, a };
    assert_eq!(syntax.color(c(2, 0)), Some(Color::Green));
    assert_eq!(syntax.color(c(6, 0)), Some(Color::Cyan));
    assert_eq!(syntax.color(c(9, 0)), Some(Color::Indexed(9)));
    assert_eq!(syntax.color(c(0, 1)), None);
}

/// A name is found in any case and spelling; one that names no theme
/// finds none.
#[test]
fn a_theme_is_found_by_its_name_in_any_spelling() {
    let all = list(Path::new("/no/such/dir"));
    let found = |name: &str| find(&all, name).map(|l| l.source.clone());
    let mocha = Some(Source::Bat(EmbeddedThemeName::CatppuccinMocha));
    for name in [
        "catppuccin-mocha",
        "Catppuccin Mocha",
        "CATPPUCCIN_MOCHA",
        "catppuccinmocha",
    ] {
        assert_eq!(found(name), mocha, "{name}");
    }
    let dark = Some(Source::Bat(EmbeddedThemeName::SolarizedDark));
    assert_eq!(found("solarized-dark"), dark);
    assert_eq!(found("Solarized (dark)"), dark);
    assert_eq!(found("1337"), Some(Source::Bat(EmbeddedThemeName::Leet)));
    assert_eq!(
        found("github"),
        Some(Source::Bat(EmbeddedThemeName::Github))
    );
    assert_eq!(found("no-such-theme"), None);
    assert_eq!(found(""), None);
    assert_eq!(found("--"), None);
}

/// Every one of bat's themes is listed once, by a name of its own, and
/// loads.
#[test]
fn every_bat_theme_is_listed_once_and_loads() {
    let all = list(Path::new("/no/such/dir"));
    assert_eq!(all.len(), EmbeddedLazyThemeSet::theme_names().len());
    for listed in &all {
        let same = find(&all, &listed.name);
        assert_eq!(same, Some(listed), "{} is found as itself", listed.name);
        assert!(load(listed, Path::new("/h")).is_ok(), "{}", listed.name);
    }
}

/// A theme of one's own: background, text and a keyword.
const MINE: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>name</key><string>Mine</string>
  <key>settings</key>
  <array>
    <dict>
      <key>settings</key>
      <dict>
        <key>background</key><string>#101820</string>
        <key>foreground</key><string>#e0e0e0</string>
      </dict>
    </dict>
    <dict>
      <key>scope</key><string>keyword</string>
      <key>settings</key><dict><key>foreground</key><string>#ff5050</string></dict>
    </dict>
  </array>
</dict>
</plist>
"##;

/// The human's own `.tmTheme` files are listed by their file name, and one
/// named as one of bat's takes its place.
#[test]
fn your_own_themes_are_listed_by_file_name() {
    let dir = tempfile::tempdir().unwrap();
    for file in ["Mine.tmTheme", "dracula.tmtheme"] {
        std::fs::write(dir.path().join(file), MINE).unwrap();
    }
    std::fs::write(dir.path().join("notes.txt"), "not a theme").unwrap();
    let all = list(dir.path());
    let bat = EmbeddedLazyThemeSet::theme_names().len();
    assert_eq!(all.len(), bat + 1, "{all:?}");
    let mine = find(&all, "mine").unwrap();
    assert_eq!(mine.name, "Mine");
    assert_eq!(mine.source, Source::File(dir.path().join("Mine.tmTheme")));
    let dracula = find(&all, "Dracula").unwrap();
    assert_eq!(
        dracula.source,
        Source::File(dir.path().join("dracula.tmtheme"))
    );
    let (palette, warning) = chosen("MINE", dir.path(), Path::new("/h"), FULL);
    assert_eq!((palette.name(), warning), ("Mine", None));
    assert_eq!(palette.bar.text, Some(Color::Rgb(0xe0, 0xe0, 0xe0)));
}

/// A theme that cannot be drawn in, a file that is no theme or a name
/// that names none, gives `ansi` and one warning naming it, and the file
/// or the dir under the home as `~`.
#[test]
fn a_theme_that_cannot_be_drawn_falls_back_to_ansi_with_one_warning() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("themes");
    std::fs::create_dir(&dir).unwrap();
    let broken = dir.join("broken.tmTheme");
    std::fs::write(&broken, "<plist><dict><key>settings").unwrap();
    let (palette, warning) = chosen("broken", &dir, home.path(), FULL);
    assert_eq!(palette.name(), DEFAULT);
    let warning = warning.unwrap();
    assert!(warning.contains("~/themes/broken.tmTheme"), "{warning}");
    let (_, warning) = chosen("broken", &dir, Path::new("/elsewhere"), FULL);
    let warning = warning.unwrap();
    assert!(warning.contains(&broken.display().to_string()), "{warning}");
    let (palette, warning) = chosen("no-such-theme", &dir, home.path(), FULL);
    assert_eq!(palette.name(), DEFAULT);
    let warning = warning.unwrap();
    assert!(warning.contains("no-such-theme"), "{warning}");
    assert!(warning.contains("~/themes"), "{warning}");
    let (palette, warning) = chosen("Dracula", &dir, home.path(), FULL);
    assert_eq!((palette.name(), warning), ("dracula", None));
}
