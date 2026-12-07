//! `ui = "tui"`: the pane at a terminal (the test plays the terminal: it
//! answers the pane's questions about itself), and every run that never
//! draws it printing what it always printed.

#[path = "tui/lines.rs"]
mod lines;
#[path = "tui/size.rs"]
mod size;
#[path = "tui/steered.rs"]
mod steered;
mod support;
#[path = "tui/wake.rs"]
mod wake;
#[path = "tui/ways_out.rs"]
mod ways_out;

use std::{
    os::fd::{AsRawFd, OwnedFd},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anvil_md::{Answer, Fence, StampOptions, parse};
use haest::mods::__private::anvil::unframed;
use serde_json::Value;
use support::{
    FOOTER, FakeModel, HIDDEN, Home, LOCAL_KEY, PANE_UP, Parent, Reply, SCRIPT, TOO_LONG, asking,
    bash,
    osc::states,
    pty::{Pty, keys_cooked, sized, words},
    reaped::{Reaped, tool_running},
    script_lines, stderr,
    two_ways::screen::{COLS, ROWS, Screen, drawn, emulated},
};

/// `haest --ui tui`'s flags, the model `local:m`.
const PANE: [&str; 6] = ["--ui", "tui", "-m", "local:m", "--workspace", "real"];

/// `haest --ui tui` with `args`, in a session of its own
/// ([`Home::command`]), its stdin, stdout and stderr on the terminal `end`.
fn pane_command(home: &Home, args: &[&str], end: &OwnedFd) -> Command {
    on_the_pane(home.command(&[&PANE[..], args].concat()), end)
}

/// `command` with its stdin, stdout and stderr on the terminal `end`.
fn on_the_pane(mut command: Command, end: &OwnedFd) -> Command {
    let on = || Stdio::from(end.try_clone().unwrap());
    command
        .env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(on())
        .stdout(on())
        .stderr(on());
    command
}

/// [`pane_command`] started; killed and reaped when dropped.
fn haest_in_the_pane(home: &Home, args: &[&str], end: &OwnedFd) -> Reaped {
    Reaped(pane_command(home, args, end).spawn().unwrap())
}

/// The terminal answers what the pane asks as it starts: it tells no
/// Shift+Enter apart, and its cursor is on row 3.
fn answer_the_panes_questions(pty: &mut Pty) {
    let asked = |q: &'static str| move |s: &str| s.contains(q);
    assert!(
        pty.wait_for(Duration::from_secs(30), asked("\x1b[c")),
        "the pane never asked about the keyboard:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[?62c");
    assert!(
        pty.wait_for(Duration::from_secs(10), asked("\x1b[6n")),
        "the pane never asked where the cursor is:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x1b[3;1R");
}

/// What a terminal of 80 by 24, the pane's in these tests, shows of
/// `screen`, row by row.
fn shown(screen: &str) -> String {
    let size = |n| std::num::NonZeroU16::new(n).unwrap();
    let mut terminal = vt100::Parser::new(size(24), size(80), 0);
    terminal.process(screen.as_bytes());
    terminal.screen().contents()
}

/// Waits up to 20 s for `child` to exit; its code.
fn exit_code(child: &mut Reaped, pty: &Pty) -> Option<i32> {
    assert!(
        child.exits(Duration::from_secs(20)),
        "haest still runs 20 s later:\n{:?}",
        pty.screen()
    );
    child.wait().unwrap().code()
}

/// The terminal reads keys a line at a time and echoes them, as a shell
/// left it; and after the pane last set it up, it was told to take paste
/// plainly again and show the caret. That last write is waited for, up to
/// 2 s: haest may be gone before the test reads all it wrote.
fn left_as_it_was(end: &OwnedFd, pty: &Pty) {
    let restored = |s: &str| {
        s.rfind("\x1b[?2004h").is_some_and(|set_up| {
            let after = &s[set_up..];
            after.contains("\x1b[?2004l") && after.contains("\x1b[?25h")
        })
    };
    let told = pty.wait_for(Duration::from_secs(2), restored);
    let screen = pty.screen();
    assert!(told, "the terminal was not restored:\n{screen:?}");
    assert!(keys_cooked(end), "keys still raw:\n{screen:?}");
}

/// The pane tells the terminal what haest does as line mode does (OSC
/// 7501, `term_status = auto`): `working` through a turn, `blocked` while
/// an approval waits in the pane, `done` once it answered, and the record
/// cleared when Ctrl+D quits.
#[test]
fn the_pane_reports_its_status_to_the_terminal_as_line_mode_does() {
    let home = Home::new("tui-term-status");
    // Outside the workspace: an approval is asked.
    let model = FakeModel::new([bash("rm -rf ../gone"), Reply::Text("done it".into())]);
    home.serve(&model);
    let gone = home.0.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let (mut pty, end) = sized(80, 24);
    let mut child = Reaped(
        pane_command(&home, &["--tools", "bash"], &end)
            .env("TERM", "xterm-ghostty")
            .env("TERM_PROGRAM", "ghostty")
            .env("TERM_PROGRAM_VERSION", "1.2.3")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .spawn()
            .unwrap(),
    );
    answer_the_panes_questions(&mut pty);
    pty.type_keys("run it\r");
    let blocked = |s: &str| states(s).last().is_some_and(|l| l == "blocked:permission");
    let asked = pty.wait_for(Duration::from_secs(30), blocked);
    assert!(asked, "never blocked:\n{:?}", states(&pty.screen()));
    // Reported as it is asked, before the pane draws the question: a key
    // read before that answers nothing.
    let drawn = pty.drawn(0, Duration::from_secs(30), |s| words(s).contains(&"[N]o:"));
    assert!(drawn, "the approval was not drawn:\n{:?}", pty.screen());
    pty.answer_once_read("y\r");
    let done = |s: &str| states(s).last().is_some_and(|l| l == "done");
    let answered = pty.wait_for(Duration::from_secs(30), done);
    assert!(answered, "never done:\n{:?}", states(&pty.screen()));
    assert!(!gone.exists(), "the answer was not the yes typed");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    // Its last write, read.
    let cleared = |s: &str| states(s).last().is_some_and(|l| l == "clear");
    let read = pty.wait_for(Duration::from_secs(2), cleared);
    let seen = states(&pty.screen());
    assert!(read, "never cleared:\n{seen:?}");
    assert_eq!(
        seen.first().map(String::as_str),
        Some("working"),
        "{seen:?}"
    );
    let blocked = seen.iter().position(|s| s == "blocked:permission");
    assert!(
        blocked.is_some_and(|at| seen[at + 1] == "working"),
        "{seen:?}"
    );
    assert_eq!(seen[seen.len() - 2..], ["done", "clear"], "{seen:?}");
}

/// A mod's ask whose description would push what is asked off a screen 100
/// by 60 if drawn whole ([`TOO_LONG`]), asked in the pane: the question
/// counts blank lines and cuts what still does not fit, so where the
/// description starts and where it ends are on the screen above the pane,
/// not hundreds of rows up in the scrollback.
#[test]
fn a_mods_ask_in_the_pane_shows_where_its_description_starts_and_ends() {
    for (i, (description, start, end)) in TOO_LONG.into_iter().enumerate() {
        let bytes = asked_in_the_pane(&format!("tui-too-long-ask-{i}"), description);
        let screen = emulated(drawn(&bytes)).screen().contents();
        for shown in ["Allow Bash?", start, end] {
            assert!(
                screen.contains(shown),
                "{shown} is not on the screen:\n{screen}"
            );
        }
    }
}

/// A mod's ask too long for the screen ([`SCRIPT`]), asked in the pane, is
/// drawn whole above what fits, as the line REPL draws it: every line of
/// it, the one a cut leaves out ([`HIDDEN`]) too, is in the scrollback.
#[test]
fn a_mods_ask_in_the_pane_too_long_for_the_screen_is_drawn_whole_above_it() {
    let bytes = asked_in_the_pane("tui-whole-above", SCRIPT);
    let screen = emulated(drawn(&bytes)).screen().contents();
    assert!(!screen.contains(HIDDEN), "nothing is cut:\n{screen}");
    let all = Screen::of(drawn(&bytes)).text();
    for line in script_lines() {
        assert!(all.contains(&line), "{line} is drawn nowhere:\n{all}");
    }
}

/// What the terminal was sent by the time the pane asked a mod's ask with
/// `description` (JavaScript, [`asking`]) in home `name`.
fn asked_in_the_pane(name: &str, description: &str) -> Vec<u8> {
    let home = Home::new(name);
    home.with_mod("ask.js", &asking(description));
    let model = FakeModel::new([bash("ls"), Reply::Text("done".into())]);
    home.serve(&model);
    let (mut pty, pty_end) = sized(COLS, ROWS);
    let _child = haest_in_the_pane(&home, &["--tools", "bash", "--mods"], &pty_end);
    answer_the_panes_questions(&mut pty);
    pty.type_keys("list the files\r");
    let asked = pty.drawn(0, Duration::from_secs(30), |s| words(s).contains(&"[N]o:"));
    assert!(asked, "the approval was not drawn:\n{:?}", pty.screen());
    pty.bytes()
}

/// An ANVIL question in the answer is asked in the pane once the turn has
/// ended, as the line REPL asks it: the row typed there goes back as the
/// next user turn, exactly the crate's stamp; then the pane goes on.
#[test]
fn an_anvil_question_is_answered_in_the_pane() {
    const BLOCK: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";
    let home = Home::new("tui-anvil");
    let asking = Reply::Text(format!("Pick one.\n\n```anvil\n{BLOCK}\n```\n"));
    let model = FakeModel::new([asking, Reply::Text("Staging it is.".into())]);
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let mut child = haest_in_the_pane(&home, &["--anvil", "choice", "deploy"], &end);
    answer_the_panes_questions(&mut pty);
    // Drawn plain, the question's row is its words with the cursor moved
    // over the blanks between them.
    let question = ["Type", "1", "to", "2:"];
    let asked = pty.drawn(0, Duration::from_secs(30), |s| {
        words(s).windows(question.len()).any(|w| w == question)
    });
    assert!(asked, "never asked:\n{:?}", pty.screen());
    pty.answer_once_read("2\r");
    let next = pty.wait_for(Duration::from_secs(30), |s| s.contains("Staging it is."));
    assert!(next, "no turn after the answer:\n{:?}", pty.screen());
    let sent = model.requests();
    assert_eq!(sent.len(), 2, "{:?}", pty.screen());
    let block = &parse(BLOCK, Fence::Complete).blocks[0];
    let pick = Answer::Pick(vec!["stage".into()]);
    let stamp = block.stamp(&pick, &StampOptions::new()).unwrap().to_xml();
    let content = &sent[1]["messages"].as_array().unwrap().last().unwrap()["content"];
    let turn: String = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    };
    assert_eq!(unframed(&turn), Some(stamp.as_str()), "{turn}");
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}

/// `/theme dracula` in the pane draws its sample in Dracula's own colors
/// at once; Ctrl+D at its question goes back to `ansi` (the pane's accent
/// the terminal's cyan again), and haest goes on in the pane until a second
/// Ctrl+D quits, the terminal as it was.
#[test]
fn theme_in_the_pane_switches_and_ctrl_d_goes_back() {
    /// Dracula's green and its accent, 24-bit; the pane's `❯` in `ansi`'s
    /// accent, the terminal's cyan.
    const DRACULA_GREEN: &str = "38;2;80;250;123";
    const DRACULA_ACCENT: &str = "38;2;107;229;253";
    const ANSI_MARK: &str = "38;5;6;49m❯";
    let home = Home::new("tui-theme");
    let model = FakeModel::new([]);
    home.serve(&model);
    let (mut pty, end) = sized(100, 40);
    let mut command = pane_command(&home, &[], &end);
    command.env("COLORTERM", "truecolor");
    let mut child = Reaped(command.spawn().unwrap());
    answer_the_panes_questions(&mut pty);
    let up = pty.wait_for(Duration::from_secs(30), |s| s.contains(PANE_UP));
    assert!(up, "no pane:\n{:?}", pty.screen());
    let typed = pty.screen().len();
    pty.type_keys("/theme dracula\r");
    // The sample, then the picker's question: a key read before the
    // question's frame is typed ahead and answers nothing.
    let question = ["Ctrl+D", "back", "to", "ansi:"];
    let asked = pty.drawn(typed, Duration::from_secs(30), |s| {
        s.contains(DRACULA_GREEN) && words(s).windows(question.len()).any(|w| w == question)
    });
    assert!(
        asked,
        "no sample in Dracula, or no question:\n{:?}",
        pty.screen()
    );
    let since = pty.screen().len();
    pty.answer_once_read("\x04");
    let back = pty.wait_for(Duration::from_secs(30), |s| s[since..].contains(ANSI_MARK));
    let after = pty.screen()[since..].to_owned();
    assert!(back, "not back in ansi:\n{after:?}");
    assert!(!after.contains(DRACULA_ACCENT), "{after:?}");
    assert!(
        child.try_wait().unwrap().is_none(),
        "Ctrl+D at /theme quit haest"
    );
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    left_as_it_was(&end, &pty);
}
