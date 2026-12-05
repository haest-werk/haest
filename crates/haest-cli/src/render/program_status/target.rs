//! Which reports the terminal haest runs on takes, read from its
//! environment. Under tmux, which drops OSC 7501, the report goes through
//! its passthrough as the pane's own record. Under GNU screen, inside tmux
//! or outside it, none goes ([`under_screen`]). OSC 9;4 goes only where it
//! is known to be drawn: a terminal that reads OSC 9 as a notification
//! shows a bar's `4;3;` as one.
//!
//! The terminals that draw it, after anstyle-progress 0.1.6 (what cargo
//! uses), each from the first version that parses it where an older one
//! takes OSC 9 for a notification:
//! - Ghostty 1.2.0 (draws it; 1.0 and 1.1 parse it and draw nothing),
//!   also over ssh, where only `TERM=xterm-ghostty` may come along;
//! - iTerm2 3.6.6, or any terminal whose `TERM_FEATURES` lists `P`
//!   (iTerm2's feature reporting);
//! - WezTerm builds from 2025-02-10 (its last release, 20240203, shows a
//!   notification);
//! - Windows Terminal (`WT_SESSION`), Konsole 26.04 (`KONSOLE_VERSION`
//!   260400), Ptyxis 48 (`PTYXIS_VERSION`);
//! - VS Code 1.97, where its `${progress}` tab title shows it.
//!
//! Never under tmux: tmux 3.8 keeps the bar for the pane and hands it on
//! to any terminal outside that names itself iTerm2 or Ghostty, whatever
//! its version (`tty-features.c`), so an old iTerm2, or cmux (a Ghostty),
//! would show it as a notification. The OSC 7501 record says the same.

/// Where reports go, and which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    /// Under tmux, the pane's record (`%12` is `tmux.12`): each report goes
    /// through tmux's passthrough and addresses it, so the terminal outside
    /// keeps one per pane. None: the terminal's root record, raw.
    pub(super) tmux_pane: Option<String>,
    /// OSC 9;4 goes too.
    pub(super) bar: bool,
}

impl Target {
    /// What the terminal whose environment `var` reads (a variable's value
    /// by its name) takes. None when it takes no report: a VTE before 0.54
    /// and the Linux console print an OSC they do not know, GNU screen
    /// passes none on whole, and a tmux pane haest cannot name would have its
    /// `clear` wipe every record on the terminal outside.
    pub(crate) fn of(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let old_vte = var("VTE_VERSION").is_some_and(|v| !at_least(&v, &[5400]));
        let console = var("TERM").is_some_and(|t| t.starts_with("linux"));
        if old_vte || console || under_screen(&var) {
            return None;
        }
        if var("TMUX").is_some_and(|t| !t.is_empty()) {
            let id = var("TMUX_PANE").and_then(|pane| pane_id(&pane))?;
            return Some(Self {
                tmux_pane: Some(id),
                bar: false,
            });
        }
        Some(Self {
            tmux_pane: None,
            bar: draws_bar(&var),
        })
    }
}

/// haest runs under GNU screen, where `var` reads the environment: `STY`
/// is its own, and a `TERM` of `screen` outside tmux (`TMUX`) may be it,
/// over SSH too. `STY` says screen is there whichever of the two runs
/// inside the other: a screen started in tmux has tmux's variables, and a
/// tmux started in screen has `STY`.
///
/// Nothing haest tells the terminal gets through screen whole, so it tells
/// it nothing there. Screen drops an OSC it does not know (7501, 9;4) and
/// prints as text the tail of one past its buffer (255 bytes in 4.0, 767
/// in 5.0). It hands a DCS's text on raw, so tmux's passthrough shows
/// `tmux;` on the terminal outside. That raw DCS, screen's own
/// passthrough, fails too: it reaches only a terminal showing haest's
/// window, so a hidden or detached one would keep `working` for good; it
/// is cut at the same buffer; and inside tmux the ST that ends tmux's
/// passthrough ends screen's DCS first. Its answer to an OSC 11 query can
/// come after the query is over (`palette/background.rs`).
pub(crate) fn under_screen(var: impl Fn(&str) -> Option<String>) -> bool {
    let screen_term = var("TERM").is_some_and(|t| t.starts_with("screen"));
    var("STY").is_some() || (screen_term && var("TMUX").is_none())
}

/// The record of tmux pane `%12`: `tmux.12`. None for anything else: an id
/// outside the protocol's grammar would be ignored.
fn pane_id(pane: &str) -> Option<String> {
    let n = pane.strip_prefix('%')?;
    let fits = (1..=27).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    fits.then(|| format!("tmux.{n}"))
}

/// The terminal outside any multiplexer draws OSC 9;4 (see the module's
/// list).
fn draws_bar(var: &impl Fn(&str) -> Option<String>) -> bool {
    // Zellij passes the terminal's own variables on, and may not pass the
    // bar.
    if var("ZELLIJ").is_some() {
        return false;
    }
    let since = |name: &str, min: &[u32]| var(name).is_some_and(|v| at_least(&v, min));
    let program = var("TERM_PROGRAM");
    let version = var("TERM_PROGRAM_VERSION");
    let program_since = |min: &[u32]| version.as_deref().is_some_and(|v| at_least(v, min));
    match program.as_deref() {
        Some("ghostty") => return version.as_deref().is_none_or(|v| at_least(v, &[1, 2])),
        Some("iTerm.app") if program_since(&[3, 6, 6]) => return true,
        Some("WezTerm") => return program_since(&[20_250_210]),
        Some("vscode") => return program_since(&[1, 97]),
        _ => {}
    }
    var("TERM").as_deref() == Some("xterm-ghostty")
        || var("WT_SESSION").is_some()
        || var("TERM_FEATURES").is_some_and(|f| lists_progress(&f))
        || since("KONSOLE_VERSION", &[260_400])
        || since("PTYXIS_VERSION", &[48])
}

/// `version` (`3.6.6`, `3.7b`, `1.2.0-main+abc`, `20250210-1234-abcd`) is
/// `min` or later: each dot-separated part's leading digits, compared in
/// order. False when it does not start with a number.
fn at_least(version: &str, min: &[u32]) -> bool {
    let parts: Vec<u32> = version
        .split('.')
        .map_while(|part| {
            let digits = part.bytes().take_while(u8::is_ascii_digit).count();
            part[..digits].parse().ok()
        })
        .collect();
    !parts.is_empty() && parts.as_slice() >= min
}

/// iTerm2's feature reporting (`TERM_FEATURES`): one code per feature, each
/// an upper-case letter and the lower-case letters and digits after it; `P`
/// is the progress bar.
fn lists_progress(features: &str) -> bool {
    let mut code = String::new();
    for c in features.chars().take_while(char::is_ascii_alphanumeric) {
        if c.is_ascii_uppercase() {
            if code == "P" {
                return true;
            }
            code.clear();
        }
        code.push(c);
    }
    code == "P"
}
