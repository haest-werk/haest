//! The answers read as they come, a byte at a time: every way an answer
//! ends, every width of channel, junk, keys around them, and answers cut off.

use super::*;

const WHITE: Rgb = (255, 255, 255);

/// DA1's answer, as xterm gives it.
const DA1: &str = "\x1b[?62;22c";

/// `read`, pushed a byte at a time, then ended.
fn scanned(read: &str) -> Answer {
    let mut scan = Scan::default();
    read.bytes().for_each(|b| scan.push(b));
    scan.end()
}

/// The answer to OSC 11 ends with ST, BEL (macOS Terminal) or the next
/// answer's ESC (rxvt-unicode 9.31); DA1's ends the exchange.
#[test]
fn the_background_is_read_however_its_answer_ends() {
    for end in ["\x1b\\", "\x07", ""] {
        let answer = scanned(&format!("\x1b]11;rgb:ffff/ffff/ffff{end}{DA1}"));
        let want = Answer {
            background: Some(WHITE),
            answered: true,
            keys: Vec::new(),
        };
        assert_eq!(answer, want, "ended by {end:?}");
    }
}

/// A channel is 1 to 4 hex digits, in any case, scaled to 8 bits;
/// rxvt-unicode's `rgba:` has an alpha, not used.
#[test]
fn every_width_of_channel_is_scaled_to_8_bits() {
    let color = |spec: &str| color(spec.as_bytes());
    assert_eq!(color("rgb:f/f/f"), Some(WHITE));
    assert_eq!(color("rgb:0/8/f"), Some((0, 136, 255)));
    assert_eq!(color("rgb:fd/f6/e3"), Some((0xfd, 0xf6, 0xe3)));
    assert_eq!(color("rgb:800/800/800"), Some((128, 128, 128)));
    assert_eq!(color("rgb:FDFD/F6F6/E3E3"), Some((0xfd, 0xf6, 0xe3)));
    assert_eq!(color("rgb:0000/2b2b/3636"), Some((0, 0x2b, 0x36)));
    assert_eq!(color("rgba:ffff/ffff/ffff/c000"), Some(WHITE));
}

/// Anything but three channels of 1 to 4 hex digits (four for `rgba:`)
/// is no color.
#[test]
fn a_color_that_is_not_one_is_none() {
    for junk in [
        "",
        "rgb:",
        "rgb:ff/ff",
        "rgb:ff/ff/ff/ff",
        "rgba:ff/ff/ff",
        "rgb:fffff/0/0",
        "rgb://0",
        "rgb:zz/00/00",
        "rgb:+f/0/0",
        "rgb: f/0/0",
        "#ffffff",
        "white",
        "rgb:ff/ff/ff\u{e9}",
    ] {
        assert_eq!(color(junk.as_bytes()), None, "{junk:?}");
    }
    let answer = scanned(&format!("\x1b]11;rgb:zz/0/0\x07{DA1}"));
    assert_eq!((answer.background, answer.answered), (None, true));
}

/// Only DA1 answered: no background, and the exchange is over.
#[test]
fn da1_alone_is_no_background_and_the_end() {
    for da1 in [DA1, "\x1b[?1;2c", "\x1b[?6c", "\x1b[?c"] {
        let answer = scanned(da1);
        assert_eq!(
            (answer.background, answer.answered),
            (None, true),
            "{da1:?}"
        );
        assert!(answer.keys.is_empty());
    }
}

/// Keys typed around the answers are kept apart from them, an arrow key's
/// escape too; the answer to OSC 10 (the foreground) is not the
/// background.
#[test]
fn keys_around_the_answers_are_keys() {
    let answer = scanned(&format!(
        "a\x03\x1b]10;rgb:0/0/0\x07\x1b[A\x1b]11;rgb:ffff/ffff/ffff\x1b\\b{DA1}"
    ));
    assert_eq!(answer.background, Some(WHITE));
    assert!(answer.answered);
    assert_eq!(answer.keys, b"a\x03\x1b[Ab");
}

/// Cut off before DA1's answer ends, nothing is answered yet, and an
/// answer to OSC 11 not yet ended is no background: a lone ESC may still
/// be ST's first byte.
#[test]
fn a_cut_off_answer_is_not_answered_yet() {
    for cut in [
        "",
        "\x1b",
        "\x1b]11;rgb:ffff/ff",
        "\x1b]11;rgb:ffff/ffff/ffff\x1b",
        "\x1b[?62;2",
        "\x1b[?",
    ] {
        let answer = scanned(cut);
        assert!(!answer.answered, "{cut:?}");
        assert_eq!(answer.background, None, "{cut:?}");
    }
    for cut in [
        "\x1b]11;rgb:ffff/ffff/ffff\x07",
        "\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?62;2",
    ] {
        let answer = scanned(cut);
        assert_eq!((answer.background, answer.answered), (Some(WHITE), false));
    }
}
