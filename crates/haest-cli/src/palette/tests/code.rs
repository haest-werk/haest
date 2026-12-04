//! A code block's tint: the bar's, fainter.

use super::*;

/// A code block's tint is the bar's, fainter: nearer the background the
/// two are drawn on and never the bar's own, as deep as the bar. For the
/// terminal's own colors and every theme, dark and light, 24-bit or not.
#[test]
fn a_code_blocks_tint_is_the_bars_fainter() {
    let light = |full| Terminal { full, light: true };
    let mut palettes: Vec<(String, Palette, Rgb)> = [FULL, DEEP_256, light(true), light(false)]
        .into_iter()
        .map(|t| {
            let p = of(EmbeddedThemeName::Ansi, t);
            (format!("ansi {t:?}"), p, screen(!t.light))
        })
        .collect();
    for (name, bg) in own_backgrounds() {
        palettes.push((format!("{name:?}"), of(name, FULL), bg));
        let ground = screen(luminance(bg) < 0.5);
        palettes.push((format!("{name:?} 256"), of(name, DEEP_256), ground));
    }
    for (name, p, ground) in palettes {
        let (bar, code) = (rgb::of(p.bar.on), rgb::of(p.code));
        let off = |c: Rgb| (luminance(c) - luminance(ground)).abs();
        assert!(
            code != bar && off(code) < off(bar),
            "{name}: {code:?} and the bar's {bar:?} on {ground:?}"
        );
        let deep = |c: Color| matches!(c, Color::Rgb(..));
        assert_eq!(deep(p.code), deep(p.bar.on), "{name}");
    }
}
