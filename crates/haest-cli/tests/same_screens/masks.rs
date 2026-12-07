//! The comparison's own parts: what a terminal shows of the bytes, what is
//! masked as changing from run to run (and nothing more), and where what
//! the keys did starts.

use crate::support::two_ways::screen::{from_the_first_line_typed, steady, text_of};

#[test]
fn a_terminal_shows_what_was_written_and_moved_over() {
    // Written, the cursor back over it, the row erased and written again.
    assert_eq!(text_of("first\r\x1b[2Ksecond\r\n\r\n"), "second");
    assert_eq!(text_of("a  \r\nb\r\n\r\n"), "a\nb");
}

#[test]
fn a_turns_clock_is_masked_and_the_rest_of_its_footer_is_not() {
    let footer = |took, time| format!("✻ Worked for {took} · done {time} · 10 in / 2 out");
    let masked = |row: &str| steady(row, &[]);
    assert_eq!(
        masked(&footer("0.0s", "12:29")),
        masked(&footer("1.6s", "12:30"))
    );
    let more = footer("0.0s", "12:29").replace("10 in", "11 in");
    assert_ne!(masked(&footer("0.0s", "12:29")), masked(&more));
}

#[test]
fn a_tool_calls_time_is_masked_and_its_input_is_not() {
    let masked = |row: &str| steady(row, &[]);
    assert_eq!(
        masked("✗ Bash(sleep 29) · 1.6s"),
        masked("✗ Bash(sleep 29) · 1.5s")
    );
    assert_ne!(
        masked("✗ Bash(sleep 29) · 1.6s"),
        masked("✗ Bash(sleep 28) · 1.6s")
    );
    assert_eq!(masked("● Bash(echo a · b)"), "● Bash(echo a · b)");
}

#[test]
fn a_spinners_phase_and_seconds_are_masked_and_what_runs_is_not() {
    let masked = |row: &str| steady(row, &[]);
    let row = |phase, took| format!("{phase} Bash sleep 29 {took} · Ctrl+C to stop");
    assert_eq!(masked(&row('⠋', "1s")), masked(&row('⠙', "2s")));
    assert_ne!(
        masked(&row('⠋', "1s")),
        masked(&row('⠋', "1s").replace("29", "28"))
    );
}

#[test]
fn session_ids_and_the_mascot_are_masked() {
    let uuid = "f126a3e7-0845-44dd-8b77-fb87ed23276a";
    assert_eq!(
        steady(&format!("haest --resume {uuid}"), &[]),
        "haest --resume <id>"
    );
    assert_eq!(
        steady("Detached from b005e606.", &["b005e606".into()]),
        "Detached from <id>."
    );
    assert_eq!(
        steady(" ▄█▄█▄     haest 0.11.1", &[]),
        steady("  ▀ ▀   ▀ ▀      haest 0.11.1", &[])
    );
    assert_ne!(
        steady(" ▄█▄█▄     haest 0.11.1", &[]),
        steady(" ▄█▄█▄     haest 0.11.2", &[])
    );
}

#[test]
fn what_the_keys_did_starts_at_the_first_line_typed() {
    let shown = "banner\n❯\n❯ say hello\n\n● Hello\n❯";
    assert_eq!(
        from_the_first_line_typed(shown),
        "❯ say hello\n\n● Hello\n❯"
    );
    assert_eq!(from_the_first_line_typed("banner\n❯"), "banner\n❯");
}
