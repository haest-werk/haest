//! What `/theme` takes from a line.

use std::path::Path;

use super::*;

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
