//! A code block's tint: the bar's, fainter; none where neither the theme
//! nor the terminal says which side of light and dark it draws on.

use super::*;

/// A code block's tint is the bar's, fainter: nearer the background the
/// two are drawn on and never the bar's own, as deep as the bar. For the
/// terminal's own colors on a terminal that says its side, and every
/// theme, dark and light, 24-bit or not.
#[test]
fn a_code_blocks_tint_is_the_bars_fainter() {
    let light = |full| Terminal {
        full,
        side: Side::Light,
    };
    let mut palettes: Vec<(String, Palette, Rgb)> = [FULL, DEEP_256, light(true), light(false)]
        .into_iter()
        .map(|t| {
            let p = of(EmbeddedThemeName::Ansi, t);
            (format!("ansi {t:?}"), p, screen(!t.light()))
        })
        .collect();
    for (name, bg) in own_backgrounds() {
        palettes.push((format!("{name:?}"), of(name, FULL), bg));
        let ground = screen(luminance(bg) < 0.5);
        palettes.push((format!("{name:?} 256"), of(name, DEEP_256), ground));
    }
    for (name, p, ground) in palettes {
        let tint = p.code.unwrap_or_else(|| panic!("{name}: no code tint"));
        let (bar, code) = (rgb::of(p.bar.on), rgb::of(tint));
        let off = |c: Rgb| (luminance(c) - luminance(ground)).abs();
        assert!(
            code != bar && off(code) < off(bar),
            "{name}: {code:?} and the bar's {bar:?} on {ground:?}"
        );
        let deep = |c: Color| matches!(c, Color::Rgb(..));
        assert_eq!(deep(tint), deep(p.bar.on), "{name}");
    }
}

/// The terminal's own colors (`ansi`, `base16`, `base16-256`) put a code
/// block on a light tint where the terminal says it is light, a dark one
/// where it says dark, and on none where it says neither: a tint for the
/// wrong side would be a slab across the answer. A diff's rows and the bar
/// keep the dark tints there. A theme with a background of its own knows
/// its side, and always has one.
#[test]
fn a_code_tint_only_where_the_side_is_known() {
    let on = |side| Terminal { full: true, side };
    let own = [
        EmbeddedThemeName::Ansi,
        EmbeddedThemeName::Base16,
        EmbeddedThemeName::Base16_256,
    ];
    for name in own {
        let code = |side| of(name, on(side)).code.map(rgb::of);
        let light = code(Side::Light).expect("a light terminal's tint");
        let dark = code(Side::Dark).expect("a dark terminal's tint");
        assert!(luminance(light) >= 0.5 && luminance(dark) < 0.5, "{name:?}");
        assert_eq!(code(Side::Unknown), None, "{name:?}");
        let unknown = of(name, on(Side::Unknown));
        let dark = of(name, on(Side::Dark));
        assert_eq!(
            (unknown.removed, unknown.added, unknown.bar),
            (dark.removed, dark.added, dark.bar),
            "{name:?}: the dark tints"
        );
    }
    let dracula = of(EmbeddedThemeName::Dracula, on(Side::Unknown));
    assert!(dracula.code.is_some(), "{dracula:?}");
}
