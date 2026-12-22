//! `haest automations serve`: the one process that runs the approved rules.
//!
//! It looks at the rules' files every [`LOOK`], and at once when a command
//! says so. A new build of haest in its place is taken up between runs: the
//! process execs itself, and every rule goes on where it stood, as after a
//! crash.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    io,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use haest::automations::{Kept, Rerun, Rule, Runner, Store};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
};

use super::{
    link::{self, Answer, Ask},
    notify::{say, show},
    program::Permanent,
    rules::{Approved, Kept as OnDisk, Places, Standing, at as at_path, host, private_dir, rule},
};

const LOOK: Duration = Duration::from_secs(5);

/// How long what runs has to stop as the supervisor ends.
const STOP: Duration = Duration::from_secs(5);

/// The longest line a command may send.
const MAX_ASK: u64 = 1024 * 1024;

/// Run the approved rules until SIGTERM, Ctrl+C or the end of its terminal.
pub(super) async fn serve(at: Places) -> Result<(), String> {
    let binary = Binary::now();
    let here = std::env::current_dir();
    let said = |e: io::Error| e.to_string();
    // Where a rule's commands start.
    std::env::set_current_dir(&at.home).map_err(|e| said(at_path(&at.home, &e)))?;
    let _only_one = lock(&at)?;
    let listener = listen(&at).map_err(said)?;
    let end = |kind| signal(kind).map_err(said);
    let mut term = end(SignalKind::terminate())?;
    let mut int = end(SignalKind::interrupt())?;
    let mut hup = end(SignalKind::hangup())?;
    let supervisor = Arc::new(Supervisor::start(at).map_err(said)?);
    let mut looks = tokio::time::interval(LOOK);
    let again = loop {
        tokio::select! {
            _ = looks.tick() => {
                supervisor.look();
                if binary.replaced() && !supervisor.is_busy() {
                    break true;
                }
            }
            came = listener.accept() => match came {
                Ok((stream, _)) => {
                    tokio::spawn(answer(stream, supervisor.clone()));
                }
                Err(error) => {
                    say(&format!("a command could not connect: {error}"));
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            _ = term.recv() => break false,
            _ = int.recv() => break false,
            _ = hup.recv() => break false,
        }
    };
    let _ = tokio::time::timeout(STOP, supervisor.stop()).await;
    let _ = fs::remove_file(link::socket(&supervisor.at.control));
    if !again {
        say("stopped");
        return Ok(());
    }
    say("a new haest is in place: it goes on from here");
    let mut same = std::process::Command::new(&binary.path);
    same.args(std::env::args_os().skip(1));
    if let Ok(here) = here {
        same.current_dir(here);
    }
    Err(format!("the new haest did not start: {}", same.exec()))
}

/// This haest's own file.
struct Binary {
    path: PathBuf,
    /// Its file system, number and time; None when it could not be read.
    was: Option<(u64, u64, i64)>,
}

impl Binary {
    fn now() -> Self {
        let this = std::env::current_exe().unwrap_or_default();
        let was = Self::read(&this);
        // A link to it is what an update moves, and it is resolved in `this`.
        let named = std::env::args_os().next().map(PathBuf::from);
        let named = named.filter(|path| path.is_absolute() && Self::read(path) == was);
        Self {
            path: named.unwrap_or(this),
            was,
        }
    }

    fn read(path: &Path) -> Option<(u64, u64, i64)> {
        let at = fs::metadata(path).ok()?;
        Some((at.dev(), at.ino(), at.mtime()))
    }

    /// Another is in its place, whole.
    fn replaced(&self) -> bool {
        let now = Self::read(&self.path);
        self.was.is_some() && now.is_some() && now != self.was
    }
}

/// Held for as long as the supervisor runs. The system lets go of it with
/// the process, however that ends.
fn lock(at: &Places) -> Result<File, String> {
    let path = at.kept.join("serve.lock");
    let open = private_dir(&at.kept).and_then(|()| {
        let mut options = File::options();
        options.create(true).append(true).open(&path)
    });
    let file = open.map_err(|e| at_path(&path, &e).to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(
            "The rules run already: another `haest automations serve` holds them (`haest automations install` started one at login, if you ran it).".into(),
        ),
        Err(TryLockError::Error(e)) => Err(at_path(&path, &e).to_string()),
    }
}

/// The socket, in a directory only this user can enter.
fn listen(at: &Places) -> io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    let path = link::socket(&at.control);
    private_dir(&at.control)?;
    fs::set_permissions(&at.control, fs::Permissions::from_mode(0o700))
        .map_err(|e| at_path(&at.control, &e))?;
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        let taken = io::Error::new(
            io::ErrorKind::AddrInUse,
            "a supervisor with another data dir listens there: give this one its own `control_dir`",
        );
        return Err(at_path(&path, &taken));
    }
    // One that crashed left it.
    let _ = fs::remove_file(&path);
    UnixListener::bind(&path).map_err(|e| at_path(&path, &e))
}

/// Read one [`Ask`] and answer it.
async fn answer(stream: UnixStream, supervisor: Arc<Supervisor>) {
    let (read, mut write) = stream.into_split();
    let mut line = String::new();
    let read = BufReader::new(read.take(MAX_ASK));
    let read = tokio::time::timeout(link::WAIT, { read }.read_line(&mut line)).await;
    if !matches!(read, Ok(Ok(1..))) {
        return;
    }
    let answer = match serde_json::from_str(&line) {
        Ok(ask) => supervisor.answer(ask),
        Err(error) => Answer {
            error: Some(format!("this haest does not know that command: {error}")),
            ..Answer::default()
        },
    };
    if let Ok(mut line) = serde_json::to_vec(&answer) {
        line.push(b'\n');
        let _ = tokio::time::timeout(link::WAIT, write.write_all(&line)).await;
    }
}

struct Supervisor {
    at: Arc<Places>,
    store: Store,
    runner: Runner<Permanent>,
    /// What it armed, by name.
    armed: Mutex<BTreeMap<String, Approved>>,
    /// What the human was told of a rule, until it is right again.
    told: Mutex<BTreeSet<String>>,
}

impl Supervisor {
    /// The approved rules, each where it stood.
    fn start(at: Places) -> io::Result<Self> {
        let (store, at) = (at.store()?, Arc::new(at));
        let program = Permanent::new(at.clone(), Some(store.clone()));
        let this = Self {
            runner: Runner::new(program),
            store,
            at,
            armed: Mutex::default(),
            told: Mutex::default(),
        };
        this.look();
        let many = held(&this.armed).len();
        say(&format!("runs {many} approved rule(s)"));
        Ok(this)
    }

    /// Arm what is approved, and stop what is not any more.
    fn look(&self) {
        // Held from here on: two may look at a time, and the one that read
        // the files first must not have the last word.
        let mut armed = held(&self.armed);
        let rules = match self.at.rules() {
            Ok(rules) => rules,
            Err(error) => {
                return self.once("", true, || format!("the rules cannot be read: {error}"));
            }
        };
        self.once("", false, String::new);
        armed.retain(|name, _| {
            let kept = rules.get(name);
            if kept.is_some_and(|kept| kept.runs().is_some()) {
                return true;
            }
            if self.runner.remove(name) {
                say(&format!(
                    "{name} is stopped: its approval or its file is gone"
                ));
            }
            // With only the file gone, it goes on from there once that is back.
            if kept.is_none_or(|kept| kept.approved.is_none())
                && let Err(error) = self.store.remove(name)
            {
                say(&format!("{name}: {error}"));
            }
            false
        });
        let mut new = Vec::new();
        for (name, kept) in &rules {
            if let Some(approved) = kept.runs()
                && armed.get(name) != Some(approved)
            {
                armed.insert(name.clone(), approved.clone());
                let rule = rule(name, &approved.text);
                self.once(&format!("{name} "), rule.is_err(), || {
                    let why = rule.as_ref().err().map_or("", String::as_str);
                    format!("does not run, this haest cannot read it: {why}")
                });
                match rule {
                    Ok(rule) => new.push(rule),
                    // Nor does the version before it, which nobody wants now.
                    Err(_) => drop(self.runner.remove(name)),
                }
            }
            self.tell_of(name, kept);
        }
        if !new.is_empty() {
            self.arm(new);
        }
    }

    /// All in one call: they may wait for each other. One that does not run
    /// yet goes on from where it stood, as it is approved now.
    fn arm(&self, rules: Vec<Rule>) {
        let kept = self.store.load().unwrap_or_else(|error| {
            say(&format!("where the rules stood does not read: {error}"));
            Kept::default()
        });
        for (path, error) in kept.unreadable {
            say(&format!("{} does not read: {error}", path.display()));
        }
        let names: Vec<_> = rules.iter().map(|rule| rule.name().to_string()).collect();
        let mut stood = kept.rules;
        stood.retain(|saved| {
            let name = saved.name();
            names.iter().any(|new| new == name) && self.runner.status(name).is_none()
        });
        for (saved, error) in self.runner.restore(stood, rules, &host()) {
            say(&format!(
                "{} starts anew: where it stood does not read: {error}",
                saved.name()
            ));
        }
        for name in names {
            say(&format!("{name} is armed"));
        }
    }

    /// Say once that a rule waits for its human.
    fn tell_of(&self, name: &str, kept: &OnDisk) {
        let waits = matches!(kept.standing(), Standing::New | Standing::Changed);
        self.once(name, waits, || match kept.standing() {
            _ if let Some(problem) = &kept.problem => format!("Its file does not read: {problem}"),
            Standing::Changed => format!(
                "Its file changed. The version you approved runs until you approve the new one: haest automations approve {name}"
            ),
            _ => format!("Waits for your approval: haest automations approve {name}"),
        });
    }

    /// Show `text` when `about` is `so` for the first time.
    fn once(&self, about: &str, so: bool, text: impl FnOnce() -> String) {
        if !so {
            held(&self.told).remove(about);
        } else if held(&self.told).insert(about.to_string()) {
            let title = match about.trim() {
                "" => "haest automations".to_string(),
                name => name.to_string(),
            };
            let text = text();
            tokio::spawn(async move { show(&title, &text).await });
        }
    }

    fn answer(&self, ask: Ask) -> Answer {
        let there = |name: &str| {
            let there = self.runner.status(name).is_some();
            there.then_some(()).ok_or(format!("No rule `{name}` runs."))
        };
        let done = match ask {
            Ask::Look => {
                self.look();
                Ok(())
            }
            Ask::Run { name, inputs } => {
                (self.runner.run(&name, &inputs)).map_err(|e| format!("Not run: {e}."))
            }
            Ask::Rerun { name, all } => {
                let from = if all { Rerun::All } else { Rerun::Failed };
                (self.runner.rerun(&name, from)).map_err(|e| format!("Not run: {e}."))
            }
            Ask::Cancel { name } => there(&name).map(|()| self.runner.cancel(&name, None)),
            Ask::Pause { name } => there(&name).map(|()| self.runner.pause(&name)),
            Ask::Resume { name } => there(&name).map(|()| self.runner.resume(&name)),
            Ask::Dispatch { kind, payload } => {
                self.runner.dispatch(kind, payload, Vec::new());
                Ok(())
            }
        };
        let rules = self.runner.rules().into_iter();
        Answer {
            error: done.err(),
            rules: rules
                .filter_map(|rule| {
                    let status = self.runner.status(rule.name())?;
                    Some((rule.name().to_string(), status))
                })
                .collect(),
        }
    }

    fn is_busy(&self) -> bool {
        let rules = self.runner.rules();
        (rules.iter()).any(|r| self.runner.status(r.name()).is_some_and(|s| s.running > 0))
    }

    async fn stop(&self) {
        self.runner.stop().await;
        #[cfg(feature = "daemon")]
        self.runner.program().sessions.ended().await;
    }
}

fn held<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
