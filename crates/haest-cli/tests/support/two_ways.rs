//! One scenario run two ways with the same keys (PLAN D94's test): haest in
//! one process at a terminal, and `haest --bg` (D71) with `haest attach` at
//! the terminal. What the terminal shows is read through a terminal
//! emulator ([`screen`]), so the two compare by their screens, not by how
//! each drew them (one process closes its prompt while a turn runs;
//! `attach` keeps it open and prints above it).

pub(crate) mod screen;
mod terminal;
mod waits;

use std::{
    process::Command,
    time::{Duration, Instant},
};

use self::{screen::steady, waits::FRAME_END};
use super::{ControlDir, FakeModel, Home, Reply, background::Background, pty::Pty, reaped::Reaped};

/// How long a run waits for anything it waits for.
const WAIT: Duration = Duration::from_secs(30);

/// The line editor has the terminal: it turned bracketed paste on and
/// started drawing ([`Pty::at_prompt`]).
const PROMPT_OPEN: &str = "\x1b[?2004h\x1b[?2026h";

/// How haest draws: the `ui` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ui {
    Line,
    Tui,
}

impl Ui {
    fn setting(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Tui => "tui",
        }
    }
}

/// Where the conversation runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// `haest` at the terminal, the session in its own process.
    OneProcess,
    /// `haest --bg`, then `haest attach` at the terminal.
    Attached,
}

/// What a case runs on: the model's script, the flags the conversation
/// gets (one process's, or `--bg`'s), what the project holds first, and
/// whether it asks for the sandbox (else the real workspace).
#[derive(Default)]
pub(crate) struct Setup {
    pub script: Vec<Reply>,
    pub args: Vec<&'static str>,
    /// Directories made in the project (`w/<dir>`) before haest starts.
    pub dirs: Vec<&'static str>,
    pub sandbox: bool,
}

/// One way's run at the terminal; every process it started ends when it
/// drops, the background session's too, and its files go.
pub(crate) struct Run {
    pub way: Way,
    ui: Ui,
    pty: Pty,
    child: Reaped,
    background: Option<Background>,
    /// Bytes of the screen when keys were last typed.
    typed_at: usize,
    /// Flushes of typed-ahead keys when keys were last typed.
    flushes_at: usize,
    /// The pane's queries answered so far.
    answered: usize,
    _model: FakeModel,
    dir: ControlDir,
    pub home: Home,
}

impl Run {
    /// `setup` run `way`, drawn as `ui` says, in a home named for `name`.
    /// The sandbox, attached, is `haest --bg` at the terminal: it refuses
    /// it, and there is nothing to attach to.
    pub(crate) fn start(name: &str, way: Way, ui: Ui, setup: &Setup) -> Self {
        // Both ways' homes are named alike, so a path that shows them
        // takes as many columns in each.
        let n = match way {
            Way::OneProcess => 1,
            Way::Attached => 2,
        };
        let name = format!("{name}-{}-{n}", ui.setting());
        let home = Home::new(&name);
        let dir = ControlDir::new(&short_name(&name));
        let model = FakeModel::new(setup.script.clone());
        home.serve(&model);
        for d in &setup.dirs {
            std::fs::create_dir_all(home.0.join("w").join(d)).unwrap();
        }
        let flag = dir.flag();
        let workspace = if setup.sandbox { "sandbox" } else { "real" };
        let base = ["-m", "local:m", "--workspace", workspace, flag.as_str()];
        let (args, background) = match (way, setup.sandbox) {
            (Way::OneProcess, _) => (owned(&base, &setup.args), None),
            (Way::Attached, true) => (owned(&[&["--bg"], &base[..]].concat(), &setup.args), None),
            (Way::Attached, false) => {
                let (bg, _) = Background::start(&home, &dir, &setup.args);
                (owned(&["attach", bg.id(), flag.as_str()], &[]), Some(bg))
            }
        };
        let (pty, child) = terminal::with_haest(&home, &args, ui);
        Self {
            way,
            ui,
            pty,
            child,
            background,
            typed_at: 0,
            flushes_at: 0,
            answered: 0,
            _model: model,
            dir,
            home,
        }
    }

    /// Attached: this terminal detaches (`/detach`) and a new one attaches,
    /// as a person who comes back to the session later. One process: the
    /// terminal stays as it is, the conversation on it.
    pub(crate) fn attach_again(&mut self) {
        let Some(bg) = &self.background else {
            return;
        };
        let args = owned(&["attach", bg.id(), self.dir.flag().as_str()], &[]);
        self.keys("/detach\r");
        assert!(
            self.child.exits(WAIT),
            "/detach did not leave:\n{}",
            self.shown()
        );
        (self.pty, self.child) = terminal::with_haest(&self.home, &args, self.ui);
        (self.typed_at, self.flushes_at, self.answered) = (0, 0, 0);
    }

    /// What the terminal shows now, scrollback and screen, as text.
    pub(crate) fn shown(&self) -> String {
        screen::text_of(&self.pty.screen())
    }

    /// [`Self::shown`] with what differs from run to run masked
    /// ([`steady`]): this run's paths and session ids too.
    pub(crate) fn steady(&self) -> String {
        let mut shown = self.shown();
        let home = &self.home.0;
        // The canonical path first: the raw one is its tail on macOS.
        if let Ok(real) = home.canonicalize() {
            shown = shown.replace(&real.display().to_string(), "<home>");
        }
        shown = shown.replace(&home.display().to_string(), "<home>");
        let ids = self
            .background
            .iter()
            .flat_map(|bg| [bg.sid.clone(), bg.id().to_owned()]);
        steady(&shown, &ids.collect::<Vec<_>>())
    }

    /// `keys` typed once haest reads them: in lines, once the line editor
    /// opened or a question dropped what was typed ahead, since the keys
    /// typed last; in the pane, once it drew a frame since then.
    pub(crate) fn keys(&mut self, keys: &str) {
        let deadline = Instant::now() + WAIT;
        while !self.reads_keys() {
            assert!(
                Instant::now() < deadline,
                "{:?} {:?}: never read keys again:\n{}",
                self.way,
                self.ui,
                self.shown()
            );
            self.answer_queries();
            std::thread::sleep(Duration::from_millis(20));
        }
        self.keys_now(keys);
    }

    /// `keys` typed now, whoever reads them: Ctrl+C mid-turn, where one
    /// process's prompt is closed and the terminal makes it SIGINT.
    pub(crate) fn keys_now(&mut self, keys: &str) {
        self.typed_at = self.pty.screen().len();
        self.flushes_at = self.pty.flushes();
        self.pty.type_keys(keys);
    }

    fn reads_keys(&self) -> bool {
        let screen = self.pty.screen();
        let since = screen.get(self.typed_at..).unwrap_or_default();
        match self.ui {
            Ui::Line => since.contains(PROMPT_OPEN) || self.pty.flushes() > self.flushes_at,
            Ui::Tui => since.contains(FRAME_END),
        }
    }

    /// Waits until the conversation runs the tool `command` (a child of
    /// the process it runs in). It ends with that process's tree when the
    /// run drops.
    pub(crate) fn runs_tool(&mut self, command: &str) {
        let parent = self.backend_pid().to_string();
        let deadline = Instant::now() + WAIT;
        loop {
            self.answer_queries();
            let found = Command::new("pgrep")
                .args(["-P", &parent, "-f", command])
                .output()
                .unwrap();
            if !found.stdout.trim_ascii().is_empty() {
                return;
            }
            assert!(Instant::now() < deadline, "{command} never ran");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// The process the conversation runs in: haest's own, or the
    /// background session's (its discovery file names it).
    fn backend_pid(&self) -> i32 {
        match &self.background {
            None => i32::try_from(self.child.id()).unwrap(),
            Some(bg) => {
                let file = self.dir.0.join(format!("{}.json", bg.sid));
                let found: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
                i32::try_from(found["pid"].as_i64().unwrap()).unwrap()
            }
        }
    }

    /// The pane's queries since the last look, answered.
    fn answer_queries(&mut self) {
        if self.ui == Ui::Tui {
            self.answered = terminal::answer_queries(&mut self.pty, self.answered);
        }
    }
}

/// A short name for a control dir, from a home's: a socket path has room
/// for few bytes.
fn short_name(name: &str) -> String {
    let sum = name
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    format!("ss{sum:08x}")
}

fn owned(base: &[&str], more: &[&str]) -> Vec<String> {
    base.iter().chain(more).map(|s| (*s).to_owned()).collect()
}
