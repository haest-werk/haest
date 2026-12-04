//! Color arithmetic on 24-bit colors: mixing two, reading one's hue and
//! lightness, and its nearest in the 256-color palette.

use crate::markdown::Color;

/// A 24-bit color: red, green, blue.
pub(crate) type Rgb = (u8, u8, u8);

/// The 256-color palette's six levels of red, green and blue in its cube.
const LEVELS: [u8; 6] = [0x00, 0x5f, 0x87, 0xaf, 0xd7, 0xff];

/// The terminal's own 16 colors as xterm draws them: what haest takes them
/// for, since no one knows what a terminal shows.
const XTERM: [Rgb; 16] = [
    (0, 0, 0),
    (205, 0, 0),
    (0, 205, 0),
    (205, 205, 0),
    (0, 0, 238),
    (205, 0, 205),
    (0, 205, 205),
    (229, 229, 229),
    (127, 127, 127),
    (255, 0, 0),
    (0, 255, 0),
    (255, 255, 0),
    (92, 92, 255),
    (255, 0, 255),
    (0, 255, 255),
    (255, 255, 255),
];

/// `c` as 24 bits: a color of the 256-color palette's cube or gray ramp as
/// it is defined, one of the terminal's own 16 as xterm draws it.
pub(super) fn of(c: Color) -> Rgb {
    let n = match c {
        Color::Rgb(r, g, b) => return (r, g, b),
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Indexed(n) => n,
    };
    match n {
        0..16 => XTERM[usize::from(n)],
        16..232 => {
            let at = |i: u8| LEVELS[usize::from(i)];
            let i = n - 16;
            (at(i / 36), at(i / 6 % 6), at(i % 6))
        }
        _ => {
            let level = 8 + 10 * (n - 232);
            (level, level, level)
        }
    }
}

/// `a` with `share` (0 to 1) of `b` mixed in.
pub(super) fn blend(a: Rgb, b: Rgb, share: f32) -> Rgb {
    // Rounded and clamped to a byte: the cast loses nothing.
    let mix = |x: u8, y: u8| {
        let mixed = f32::from(x) + (f32::from(y) - f32::from(x)) * share;
        mixed.round().clamp(0.0, 255.0) as u8
    };
    (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2))
}

/// `c`'s hue in degrees (0 to 360; a gray's is 0) and its chroma, how
/// colorful it is (0, a gray, to 1): HSL's and HSV's.
pub(super) fn hue(c: Rgb) -> (f32, f32) {
    let [r, g, b] = [c.0, c.1, c.2].map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let chroma = max - min;
    let hue = if chroma == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / chroma).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / chroma + 2.0)
    } else {
        60.0 * ((r - g) / chroma + 4.0)
    };
    (hue, chroma)
}

/// How light `c` looks, 0 to 1: its relative luminance (sRGB weights, no
/// gamma), where a background reads as dark below a half.
pub(super) fn luminance(c: Rgb) -> f32 {
    (0.2126 * f32::from(c.0) + 0.7152 * f32::from(c.1) + 0.0722 * f32::from(c.2)) / 255.0
}

/// The 256-color palette's color nearest `c`: the 6x6x6 cube's
/// (16 to 231) or the gray ramp's (232 to 255), whichever is closer. tmux's
/// `colour_find_rgb`; the 16 the terminal sets itself are never picked,
/// since no one knows what they show.
pub(crate) fn nearest_256(c: Rgb) -> u8 {
    let step = |v: u8| match v {
        0..48 => 0,
        48..114 => 1,
        _ => (v - 35) / 40,
    };
    let (r, g, b) = (step(c.0), step(c.1), step(c.2));
    let cube = 16 + 36 * r + 6 * g + b;
    let at = |i: u8| LEVELS[usize::from(i)];
    let near = (at(r), at(g), at(b));
    if near == c {
        return cube;
    }
    let average = (u16::from(c.0) + u16::from(c.1) + u16::from(c.2)) / 3;
    let gray_step = if average > 238 {
        23
    } else {
        average.saturating_sub(3) / 10
    };
    // At most 23: the ramp's last step.
    let gray_step = u8::try_from(gray_step).unwrap_or(23);
    let level = 8 + 10 * gray_step;
    let distance = |to: Rgb| {
        let d = |x: u8, y: u8| (i32::from(x) - i32::from(y)).pow(2);
        d(to.0, c.0) + d(to.1, c.1) + d(to.2, c.2)
    };
    if distance((level, level, level)) < distance(near) {
        232 + gray_step
    } else {
        cube
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A color of the cube is itself; a gray is the ramp's; anything
    /// else the closer of the two, as tmux picks.
    #[test]
    fn the_nearest_256_color_is_the_cubes_or_the_grays() {
        assert_eq!(nearest_256((0xff, 0x00, 0x00)), 196);
        assert_eq!(nearest_256((0x5f, 0x87, 0xaf)), 67);
        assert_eq!(nearest_256((0x00, 0x00, 0x00)), 16);
        assert_eq!(nearest_256((0xff, 0xff, 0xff)), 231);
        assert_eq!(nearest_256((0x80, 0x80, 0x80)), 244);
        assert_eq!(nearest_256((0x30, 0x30, 0x30)), 236);
        assert_eq!(nearest_256((61, 1, 0)), 52);
        // Dracula's pink and green.
        assert_eq!(nearest_256((0xff, 0x79, 0xc6)), 212);
        assert_eq!(nearest_256((0x50, 0xfa, 0x7b)), 84);
    }

    /// Each color of the 256-color palette past the terminal's own 16 is
    /// its own nearest; those 16 are xterm's.
    #[test]
    fn a_color_of_the_256_color_palette_is_its_24_bits() {
        for n in 16..=255 {
            assert_eq!(nearest_256(of(Color::Indexed(n))), n);
        }
        assert_eq!(of(Color::Indexed(196)), (0xff, 0, 0));
        assert_eq!(of(Color::Indexed(244)), (128, 128, 128));
        assert_eq!(of(Color::Cyan), of(Color::Indexed(6)));
        assert_eq!(of(Color::Rgb(1, 2, 3)), (1, 2, 3));
    }

    #[test]
    fn hue_and_chroma_are_hsls() {
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.01;
        assert!(close(hue((255, 0, 0)), (0.0, 1.0)));
        assert!(close(hue((0, 255, 0)), (120.0, 1.0)));
        assert!(close(hue((0, 0, 255)), (240.0, 1.0)));
        assert!(close(hue((255, 0, 128)), (329.9, 1.0)));
        assert!(close(hue((255, 128, 128)), (0.0, 0.498)));
        assert!(close(hue((128, 128, 128)), (0.0, 0.0)));
    }

    #[test]
    fn a_blend_takes_its_share_of_the_second() {
        assert_eq!(blend((0, 0, 0), (200, 100, 50), 0.0), (0, 0, 0));
        assert_eq!(blend((0, 0, 0), (200, 100, 50), 1.0), (200, 100, 50));
        assert_eq!(blend((0, 100, 200), (200, 100, 0), 0.5), (100, 100, 100));
    }
}
