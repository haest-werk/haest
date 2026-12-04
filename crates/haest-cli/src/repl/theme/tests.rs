//! What `/theme` takes from a line.

use std::path::Path;

use super::*;
use crate::palette::Ground;

#[test]
fn the_command_is_theme_and_what_follows_it() {
    assert_eq!(command("/theme"), Some(""));
    assert_eq!(command("  /theme  "), Some(""));
    assert_eq!(
        command("/theme Catppuccin Mocha "),
        Some("Catppuccin Mocha")
    );
    assert_eq!(command("/themes"), None);
    assert_eq!(command("theme dracula"), None);
    assert_eq!(command("/expand"), None);
}

/// Enter alone keeps what shows; a number counts from 1; a name is found
/// in any spelling; a name that is a number is its name past the list's
/// end.
#[test]
fn a_theme_is_picked_by_its_number_or_its_name() {
    let list = palette::list(Path::new("/nowhere"));
    let named = |name: &str| list.iter().find(|l| l.name == name).unwrap();
    assert_eq!(pick(&list, "\n"), Pick::Keep);
    assert_eq!(pick(&list, "  "), Pick::Keep);
    assert_eq!(pick(&list, "1\n"), Pick::Theme(&list[0]));
    assert_eq!(
        pick(&list, &list.len().to_string()),
        Pick::Theme(&list[list.len() - 1])
    );
    assert_eq!(pick(&list, "DRACULA\n"), Pick::Theme(named("dracula")));
    assert_eq!(
        pick(&list, "catppuccin mocha"),
        Pick::Theme(named("catppuccin-mocha"))
    );
    assert_eq!(pick(&list, "1337"), Pick::Theme(named("1337")));
    assert_eq!(pick(&list, "0"), Pick::Unknown);
    assert_eq!(pick(&list, "no such theme"), Pick::Unknown);
}

/// Keeping a theme says the line that keeps it in the config file, and
/// that file, under the home as `~`. The setting spells the name as one
/// can, and finds the theme: a file's name may have spaces and quotes.
#[test]
fn keeping_a_theme_says_how_to_keep_it_past_this_run() {
    let said = kept("dracula", Path::new("/h/.config/haest"), Path::new("/h"));
    assert!(said.contains("theme = \"dracula\""), "{said}");
    assert!(said.contains("~/.config/haest/config.toml"), "{said}");
    assert!(said.contains("HAEST_THEME=dracula"), "{said}");
    let elsewhere = kept("dracula", Path::new("/c"), Path::new("/h"));
    assert!(elsewhere.contains("/c/config.toml"), "{elsewhere}");
    for name in ["My Theme", "say \"hi\" \\ there"] {
        let list = [Listed {
            name: name.into(),
            source: palette::Source::File(format!("/c/themes/{name}.tmTheme").into()),
        }];
        let said = kept(name, Path::new("/c"), Path::new("/h"));
        let setting = palette::slug(name);
        assert!(
            setting.chars().all(|c| c.is_alphanumeric() || c == '-'),
            "{setting}"
        );
        assert!(said.contains(&format!("theme = \"{setting}\"")), "{said}");
        assert!(
            said.contains(&format!("HAEST_THEME={setting} "))
                || said.ends_with(&format!("HAEST_THEME={setting}.")),
            "{said}"
        );
        assert_eq!(palette::find(&list, &setting), Some(&list[0]), "{name}");
    }
}

/// The picker lists the themes that draw in the terminal's own colors
/// first, then those on the terminal's side of light and dark, then the
/// other side's, then a file that cannot be read; and a number picks the
/// theme shown with it.
#[test]
fn the_picker_lists_the_terminals_colors_then_its_side_then_the_other() {
    let mut list = palette::list(Path::new("/nowhere"));
    list.push(Listed {
        name: "Gone".into(),
        source: palette::Source::File("/nowhere/Gone.tmTheme".into()),
    });
    let names = |light: bool| -> Vec<(Ground, Vec<String>)> {
        palette::grouped(list.clone(), Path::new("/nowhere"), light)
            .into_iter()
            .map(|(g, group)| (g, group.into_iter().map(|l| l.name).collect()))
            .collect()
    };
    let dark = names(false);
    let grounds: Vec<Ground> = dark.iter().map(|(g, _)| *g).collect();
    let order = [
        Ground::Terminal,
        Ground::Dark,
        Ground::Light,
        Ground::Unread,
    ];
    assert_eq!(grounds, order);
    assert_eq!(dark[0].1, ["ansi", "base16", "base16-256"]);
    assert!(dark[1].1.contains(&"dracula".to_owned()), "{dark:?}");
    assert!(
        dark[2].1.contains(&"solarized-light".to_owned()),
        "{dark:?}"
    );
    assert_eq!(dark[3].1, ["Gone"]);
    let light: Vec<Ground> = names(true).iter().map(|(g, _)| *g).collect();
    let order = [
        Ground::Terminal,
        Ground::Light,
        Ground::Dark,
        Ground::Unread,
    ];
    assert_eq!(light, order);

    let shown: Vec<Listed> = palette::grouped(list, Path::new("/nowhere"), false)
        .into_iter()
        .flat_map(|(_, group)| group)
        .collect();
    let fourth = &shown[3];
    assert_eq!(pick(&shown, "4"), Pick::Theme(fourth));
}

/// After a theme is on show, the question says on one line what the list
/// that scrolled away said: the numbers it takes, the theme Enter keeps,
/// the one Ctrl+D goes back to.
#[test]
fn the_question_names_the_numbers_and_what_enter_and_ctrl_d_do() {
    let first = question(32, "ansi", None);
    assert!(first.contains("1-32") && first.contains("ansi"), "{first}");
    let shown = question(32, "ansi", Some("dracula"));
    assert!(shown.contains("1-32"), "{shown}");
    for part in ["dracula", "ansi", "Enter", "Ctrl+D"] {
        assert!(shown.contains(part), "{part} in {shown}");
    }
    assert_eq!(shown.lines().count(), 1, "{shown}");
}
