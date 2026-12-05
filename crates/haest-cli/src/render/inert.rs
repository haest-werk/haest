//! Nothing haest writes to a terminal can act on it: [`inert`] escapes what
//! would, and the answer goes through it too unless stdout is a regular file.

use std::{
    borrow::Cow,
    ffi::{OsStr, OsString},
    io::IsTerminal,
    os::fd::AsFd,
};

use haest::config::Markdown;

use super::{
    Renderer,
    answer::{columns, opens_links, stderr_columns},
    program_status::Target,
};

/// What a renderer on this process's terminal is asked for
/// ([`Renderer::terminal`]). The default: lines, no spinner, the `markdown`
/// setting's default, no status reported.
#[derive(Clone, Copy, Default)]
pub(crate) struct TerminalOptions {
    /// One JSON line per frame on stdout (`--json`).
    pub(crate) json: bool,
    /// `spinner = auto`: the spinner may be drawn, where [`spins`] says.
    pub(crate) spinner: bool,
    /// The `markdown` setting.
    pub(crate) markdown: Markdown,
    /// The conversation's own terminal, with `term_status = auto`: its
    /// status may be reported to it (never a watcher's, or `--stdio`).
    pub(crate) program_status: bool,
}

impl Renderer<std::io::Stdout, std::io::Stderr> {
    /// The renderer on this process's stdout and stderr, as `opts` asks. The
    /// spinner is drawn only where [`spins`] says. The answer is drawn as
    /// markdown only when `markdown` says auto, stdout is a terminal that is
    /// not dumb (`TERM=dumb`: no escapes), and the stream is not `--json`.
    /// Styles go to stderr, the human's turn is drawn as a block there, and
    /// the status is reported as `program_status` asks (wherever stdout
    /// goes, never with `--json`, in the form the terminal takes:
    /// [`Target::of`]), all only where [`styles`] says. With `NO_COLOR` set
    /// ([`no_color`]) nothing it writes carries a color.
    pub(crate) fn terminal(opts: TerminalOptions) -> Self {
        let TerminalOptions {
            json,
            spinner,
            markdown,
            program_status,
        } = opts;
        let stdout = std::io::stdout();
        let file = is_a_file(&stdout);
        let term = std::env::var_os("TERM");
        let color = styles(&std::io::stderr(), term.as_deref());
        let dumb = term.as_deref() == Some(OsStr::new("dumb"));
        let draws = !json && markdown == Markdown::Auto && stdout.is_terminal() && !dumb;
        let spinner = spinner && spins(&stdout, term);
        let reports = program_status && color;
        let to = reports
            .then(|| Target::of(|name| std::env::var(name).ok()))
            .flatten();
        let r = Renderer::new(stdout, std::io::stderr(), json, color)
            .with_no_color(no_color(std::env::var_os("NO_COLOR").as_deref()))
            .with_spinner(spinner)
            .with_program_status(to)
            .with_wall_clock(super::cost::local_time)
            .with_echo(color)
            .tool_blocks(stderr_columns);
        // Byte for byte only into a file: a pipe can end on this terminal
        // (`| tee out.md`), right where a question is asked.
        if file {
            return r;
        }
        let r = r.inert_answer();
        if draws {
            r.markdown(columns, opens_links(|name| std::env::var(name).ok()))
        } else {
            r
        }
    }
}

/// The spinner may be drawn beside this `stdout`, at a terminal of type
/// `term`. stdout is the terminal or a regular file: through a pipe (`|
/// tee out.md`) the answer reaches the screen later than haest wrote it, so
/// the spinner's next draw would erase the narration's line before its
/// newline lands. And the terminal is not `dumb`, which cannot erase a line
/// (cargo draws no progress bar there either).
fn spins(stdout: &(impl AsFd + IsTerminal), term: Option<OsString>) -> bool {
    (stdout.is_terminal() || is_a_file(stdout)) && term.as_deref() != Some(OsStr::new("dumb"))
}

/// Styles (bold, dim, color) go to `stderr`, at a terminal of type `term`:
/// it is a terminal, and not a dumb one, which would show each escape as
/// text. What else writes escapes to stderr (the human's turn drawn as a
/// block, the status reported to the terminal) asks this too.
fn styles(stderr: &impl IsTerminal, term: Option<&OsStr>) -> bool {
    stderr.is_terminal() && term != Some(OsStr::new("dumb"))
}

/// `NO_COLOR`'s value (`value`) asks for no color: it is set and not
/// empty, whatever it says (no-color.org).
fn no_color(value: Option<&OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

/// `out` is a regular file (`> out.md`), not a terminal, a pipe or a socket.
pub(crate) fn is_a_file(out: &impl AsFd) -> bool {
    file_type(out).is_some_and(|t| t.is_file())
}

/// What `fd` is open on (a file, a pipe, a terminal, ...); None when that
/// cannot be told.
pub(crate) fn file_type(fd: &impl AsFd) -> Option<std::fs::FileType> {
    let file = std::fs::File::from(fd.as_fd().try_clone_to_owned().ok()?);
    file.metadata().ok().map(|m| m.file_type())
}

/// `text` with nothing in it a terminal acts on: every control character but
/// a newline and a tab, and every character that reorders or hides text, as
/// its escape (`\u{1b}`, `\r`, `\u{202e}`). An escape is printable, so a
/// second pass changes nothing.
pub(crate) fn inert(text: &str) -> Cow<'_, str> {
    let acts = |c: char| hides(c) || (c.is_control() && c != '\n' && c != '\t');
    if !text.chars().any(acts) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if hides(c) {
            out.extend(c.escape_unicode());
        } else if acts(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

/// Bidi controls and zero-width characters: they reorder text or hide it.
/// U+2065, unassigned between them, is default-ignorable: a terminal draws
/// it as nothing too.
pub(crate) fn hides(c: char) -> bool {
    matches!(c,
        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// `text` cut to `max` characters, its last one `…` when it is cut.
pub(super) fn shortened(text: &str, max: usize) -> Cow<'_, str> {
    if text.chars().count() > max {
        let kept = text.chars().take(max.saturating_sub(1));
        Cow::Owned(kept.chain(['…']).collect())
    } else {
        Cow::Borrowed(text)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use haest::LoopEvent;
    use serde_json::json;

    use super::*;
    use crate::render::{
        Level,
        tests::{call, render, tool_result},
    };

    /// Nothing the model, a tool call's input or a notice carries reaches the
    /// terminal raw: no escape sequence or carriage return can redraw the
    /// screen around an approval question, and no bidi control can reorder it.
    #[test]
    fn nothing_from_the_model_or_a_tool_reaches_a_terminal_raw() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        {
            let mut r = Renderer::new(&mut out, &mut err, false, false).inert_answer();
            r.event(
                &LoopEvent::TextDelta {
                    text: "I'll clean the build.\x1b[2J\x1b[H\x1b[2;3r\x1b[2H\n".into(),
                },
                Instant::now(),
            );
            let bash = call(
                "Bash",
                json!({"command": "true \x1b[2J\x1b[3;4r\x1b[1;1H\x1b[8m"}),
            );
            r.event(&tool_result(bash, false), Instant::now());
            r.notice(Level::Warning, "a server said\r\x1b[2KAllow Bash?");
            r.ask("Allow Bash? \u{202e}dlihc\u{202c}\n[y]es / [a]lways / [N]o: ");
        }
        for (name, bytes) in [("stdout", out), ("stderr", err.clone())] {
            let text = String::from_utf8(bytes).unwrap();
            let raw: Vec<char> = text
                .chars()
                .filter(|&c| hides(c) || (c.is_control() && c != '\n'))
                .collect();
            assert!(raw.is_empty(), "{name}: {raw:?} in {text:?}");
        }
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains(r"true \u{1b}[2J"), "{err}");
        let once = inert("\x1b[2J\r\u{202e}").into_owned();
        assert_eq!(inert(&once), once, "a second pass changes nothing");
    }

    /// `NO_COLOR` set to anything but empty asks for no color.
    #[test]
    fn no_color_is_any_value_but_empty() {
        assert!(no_color(Some(OsStr::new("1"))));
        assert!(no_color(Some(OsStr::new("false"))));
        assert!(!no_color(Some(OsStr::new(""))));
        assert!(!no_color(None));
    }

    /// Into a file the answer goes byte for byte (`haest -p ... > out.md`).
    #[test]
    fn an_answer_into_a_file_keeps_its_bytes() {
        let text = "a\tb\x1b[1mc\u{202e}d\r\n";
        let (out, _) = render(false, &[LoopEvent::TextDelta { text: text.into() }]);
        assert_eq!(out, text);
    }

    /// The answer keeps its bytes only into a regular file: a pipe (`| tee
    /// out.md`, `| cat`) can end on the terminal where a question is asked.
    #[test]
    fn only_a_regular_file_takes_the_answer_byte_for_byte() {
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(is_a_file(&file));
        let (_reader, writer) = std::io::pipe().unwrap();
        assert!(!is_a_file(&writer), "a pipe can end on the terminal");
    }

    /// The spinner is drawn beside a stdout that is the terminal or a file,
    /// never one that pipes the answer on (`| tee out.md` writes it to the
    /// screen later), and never at a dumb terminal.
    #[test]
    fn the_spinner_spins_only_where_the_answer_lands_in_order() {
        let xterm = || Some("xterm-256color".into());
        let (_keyboard, screen) = crate::ask::tests::terminal();
        assert!(spins(&screen, xterm()));
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(spins(&file, xterm()));
        assert!(spins(&file, None), "no TERM is no dumb terminal");
        let (_reader, pipe) = std::io::pipe().unwrap();
        let pipe = std::os::fd::OwnedFd::from(pipe);
        assert!(!spins(&pipe, xterm()), "the answer lands late");
        assert!(
            !spins(&screen, Some("dumb".into())),
            "it cannot erase a line"
        );
    }

    /// Styles go to a stderr that is a terminal taking escapes: never to a
    /// pipe or a file, and never to a dumb terminal, which would show each
    /// escape as text.
    #[test]
    fn styles_go_only_to_a_terminal_that_takes_escapes() {
        let xterm = Some(OsStr::new("xterm-256color"));
        let (_keyboard, screen) = crate::ask::tests::terminal();
        assert!(styles(&screen, xterm));
        assert!(styles(&screen, None), "no TERM is no dumb terminal");
        assert!(!styles(&screen, Some(OsStr::new("dumb"))), "dumb");
        let (_reader, pipe) = std::io::pipe().unwrap();
        assert!(!styles(&std::os::fd::OwnedFd::from(pipe), xterm), "a pipe");
    }
}
