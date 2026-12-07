//! One scenario run two ways with the same keys (PLAN D94's test): haest in
//! one process at a terminal, and `haest --bg` (D71) with `haest attach` at
//! the terminal. What the terminal shows is read through a terminal
//! emulator ([`screen`]), so the two compare by their screens, not by how
//! each drew them (one process closes its prompt while a turn runs;
//! `attach` keeps it open and prints above it).

pub(crate) mod screen;
mod terminal;
mod waits;

use std::time::{Duration, Instant};

use self::screen::{Screen, drawn, masks::steady};
use super::{
    ControlDir, FakeModel, Home, Reply,
    background::Background,
    pty::{FRAME_END, PROMPT_OPEN, Pty, SILENT_GRACE, find},
    reaped::{Reaped, Watched, tool_running_under},
};

/// How long a run waits for anything it waits for.
const WAIT: Duration = Duration::from_secs(30);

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
/// the workspace it asks for (`--workspace`).
pub(crate) struct Setup {
    pub script: Vec<Reply>,
    pub args: Vec<&'static str>,
    /// Directories made in the project (`w/<dir>`) before haest starts.
    pub dirs: Vec<&'static str>,
    pub workspace: &'static str,
}

impl Default for Setup {
    /// No replies, no flags, no dirs, the real workspace.
    fn default() -> Self {
        Self {
            script: Vec::new(),
            args: Vec::new(),
            dirs: Vec::new(),
            workspace: "real",
        }
    }
}

/// One way's run at the terminal; every process it started ends when it
/// drops, the background session's too, and its files go.
pub(crate) struct Run {
    pub way: Way,
    ui: Ui,
    pty: Pty,
    child: Reaped,
    background: Option<Background>,
    /// The tools the run waited for ([`Run::runs_tool`]).
    tools: Vec<Watched>,
    /// Bytes on the screen when keys were last typed.
    typed_at: usize,
    /// Flushes of typed-ahead keys when keys were last typed.
    flushes_at: usize,
    _model: FakeModel,
    dir: ControlDir,
    pub home: Home,
}

impl Run {
    /// `setup` run `way`, drawn as `ui` says, in a home named for `name`,
    /// once its terminal is [`ready`](Run::ready) for keys. Attached, the
    /// session `haest --bg` started fails the run where it does not start.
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
        let (args, background) = match way {
            Way::OneProcess => {
                let base = [
                    "-m",
                    "local:m",
                    "--workspace",
                    setup.workspace,
                    flag.as_str(),
                ];
                (owned(&base, &setup.args), None)
            }
            Way::Attached => {
                let (bg, _) = Background::start_in(&home, &dir, setup.workspace, &setup.args);
                (owned(&["attach", bg.id(), flag.as_str()], &[]), Some(bg))
            }
        };
        let (pty, child) = terminal::with_haest(&home, &args, ui);
        let run = Self {
            way,
            ui,
            pty,
            child,
            background,
            tools: Vec::new(),
            typed_at: 0,
            flushes_at: 0,
            _model: model,
            dir,
            home,
        };
        run.ready();
        run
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
        (self.typed_at, self.flushes_at) = (0, 0);
        self.ready();
    }

    /// What the terminal shows now ([`drawn`]), scrollback and screen.
    fn screen(&self) -> Screen {
        Screen::of(drawn(&self.pty.bytes()))
    }

    /// [`Self::screen`] as text, a line per row.
    pub(crate) fn shown(&self) -> String {
        self.screen().text()
    }

    /// [`Self::screen`] with what differs from run to run masked
    /// ([`steady`]): this run's paths and session ids too.
    pub(crate) fn steady(&self) -> Screen {
        let home = &self.home.0;
        // The canonical path first: the raw one is its tail on macOS.
        let mut known: Vec<(String, &str)> = home
            .canonicalize()
            .iter()
            .map(|real| (real.display().to_string(), "<home>"))
            .collect();
        known.push((home.display().to_string(), "<home>"));
        // Its own name, where a row folds the path before it (the banner).
        if let Some(name) = home.file_name() {
            known.push((name.to_string_lossy().into_owned(), "<home>"));
        }
        if let Some(bg) = &self.background {
            known.push((bg.sid.clone(), "<id>"));
            known.push((bg.id().to_owned(), "<id>"));
        }
        steady(self.screen(), &known)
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
            std::thread::sleep(Duration::from_millis(20));
        }
        self.keys_now(keys);
    }

    /// `keys` typed to the question just shown, once it takes them: as
    /// [`Run::keys`], after [`SILENT_GRACE`] (the pane and `haest attach`
    /// give no sign; a line question still drops what was typed ahead).
    pub(crate) fn answer(&mut self, keys: &str) {
        std::thread::sleep(SILENT_GRACE);
        self.keys(keys);
    }

    /// `keys` typed now, whoever reads them: Ctrl+C mid-turn, where one
    /// process's prompt is closed and the terminal makes it SIGINT.
    pub(crate) fn keys_now(&mut self, keys: &str) {
        self.typed_at = self.pty.bytes().len();
        self.flushes_at = self.pty.flushes();
        self.pty.type_keys(keys);
    }

    fn reads_keys(&self) -> bool {
        let bytes = self.pty.bytes();
        let since = bytes.get(self.typed_at..).unwrap_or_default();
        match self.ui {
            Ui::Line => find(since, PROMPT_OPEN).is_some() || self.pty.flushes() > self.flushes_at,
            Ui::Tui => find(since, FRAME_END).is_some(),
        }
    }

    /// Waits until the conversation runs the tool `command` (a child of
    /// the process it runs in: haest's own, or the background session's).
    /// It ends when the run drops, if it has not by then.
    pub(crate) fn runs_tool(&mut self, command: &str) {
        let parent = match &self.background {
            None => i32::try_from(self.child.id()).unwrap(),
            Some(bg) => bg.pid().expect("the background session runs"),
        };
        self.tools.push(tool_running_under(parent, command));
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
