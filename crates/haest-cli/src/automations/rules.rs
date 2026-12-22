//! The permanent rules on disk: the human's files, and the copies their
//! approval made. Only a copy ever runs.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};

use haest::{
    automations::{Host, Rule, StepKind, Store},
    config::{Loaded, ProjectFile, Source},
};

/// Where the permanent rules and what haest keeps of them are.
#[derive(Debug, Clone)]
pub(super) struct Places {
    /// The human's files: `<config_dir>/automations`.
    pub files: PathBuf,
    /// What haest keeps: `<data_dir>/automations`.
    pub kept: PathBuf,
    /// Where haest's sockets go, the supervisor's and the sessions'.
    pub control: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    /// Where a rule's commands run, and its relative paths start.
    pub home: PathBuf,
    /// Where this command was typed.
    pub cwd: PathBuf,
    /// The environment of a rule's commands: what a conversation's get. A
    /// provider's key is in it only when the human's settings pass it on.
    pub env: Vec<(String, String)>,
}

impl Places {
    /// An error when a repository's config says where they are: it would
    /// bring its own approvals along.
    pub(super) fn of(loaded: &Loaded) -> Result<Self, String> {
        let (s, resolved) = (&loaded.config.settings, &loaded.resolved);
        if let (ProjectFile::Read(project), said) =
            (&resolved.project_file, resolved.source("data_dir"))
            && (matches!(&said, Source::File(file) if file == project)
                || matches!(said, Source::Profile(_)))
        {
            return Err(format!(
                "{} may set `data_dir`, where the approvals of your rules are, and those are yours alone. Run this somewhere else, or name your own with --data-dir.",
                project.display(),
            ));
        }
        let env = (loaded.child_env.vars().iter())
            .chain(loaded.passed_env.vars())
            .map(|(name, value)| (name.clone(), value.clone()));
        Ok(Self {
            files: s.config_dir.join("automations"),
            kept: s.data_dir.join("automations"),
            control: loaded.config.control_dir(),
            config_dir: s.config_dir.clone(),
            data_dir: s.data_dir.clone(),
            home: s.home.clone(),
            cwd: s.cwd.clone(),
            env: env.collect(),
        })
    }

    /// Where each rule stands, and the logs.
    pub(super) fn store(&self) -> io::Result<Store> {
        Store::open(self.kept.join("state"))
    }

    fn approved(&self) -> PathBuf {
        self.kept.join("approved")
    }

    /// The approved copies of rules that are over, so none starts anew.
    fn ended(&self) -> PathBuf {
        self.kept.join("ended")
    }

    /// Every permanent rule there is or was approved, by name.
    pub(super) fn rules(&self) -> io::Result<BTreeMap<String, Kept>> {
        let mut all: BTreeMap<String, Kept> = BTreeMap::new();
        for (name, path) in yaml_files(&self.files)? {
            // One that does not read stops no other, nor its approved copy.
            let (text, problem) = match there(read(&path)) {
                Ok(Some(text)) => (text, None),
                Ok(None) => continue,
                Err(error) => (String::new(), Some(error.to_string())),
            };
            let kept = all.entry(name).or_default();
            (kept.file, kept.problem) = (Some((path, text)), problem);
        }
        for (name, path) in yaml_files(&self.approved())? {
            let at = fs::metadata(&path).and_then(|at| at.modified());
            if let (Some(text), Some(at)) = (there(read(&path))?, there(at)?) {
                all.entry(name).or_default().approved = Some(Approved { text, at });
            }
        }
        for (name, path) in yaml_files(&self.ended())? {
            if let Some(text) = there(read(&path))? {
                all.entry(name).or_default().ended = Some(text);
            }
        }
        Ok(all)
    }

    /// `text` runs as the rule `name` from now on.
    pub(super) fn approve(&self, name: &str, text: &str) -> io::Result<()> {
        write(&copy(&self.approved(), name), text)?;
        gone(&copy(&self.ended(), name))
    }

    /// Nothing runs as the rule `name` until it is approved again.
    pub(super) fn revoke(&self, name: &str) -> io::Result<()> {
        gone(&copy(&self.approved(), name))?;
        gone(&copy(&self.ended(), name))
    }

    /// `over` is: it does not start anew at the next look. False when
    /// another was approved in its place meanwhile: that one does.
    pub(super) fn end(&self, over: &Rule) -> io::Result<bool> {
        let name = over.name();
        let approved = copy(&self.approved(), name);
        let Some(text) = there(read(&approved))? else {
            return Ok(true);
        };
        if rule(name, &text).as_ref() != Ok(over) {
            return Ok(false);
        }
        private_dir(&self.ended())?;
        fs::rename(approved, copy(&self.ended(), name))?;
        Ok(true)
    }
}

/// What an approval let run, and when it was given: the same text approved
/// again starts a rule that was over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Approved {
    pub text: String,
    pub at: SystemTime,
}

/// A permanent rule: the human's file and what haest keeps of it.
#[derive(Debug, Default)]
pub(super) struct Kept {
    pub file: Option<(PathBuf, String)>,
    /// Why the file does not read, when it does not. Its text is empty.
    pub problem: Option<String>,
    pub approved: Option<Approved>,
    ended: Option<String>,
}

/// Where a permanent rule stands with its human.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// Nobody approved it yet.
    New,
    Approved,
    /// Its file is another than the approved one, which goes on.
    Changed,
    /// It ran for as long as it was to.
    Ended,
    /// Its file is gone, so it does not run.
    Gone,
}

impl Standing {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Approved => "approved",
            Self::Changed => "changed",
            Self::Ended => "ended",
            Self::Gone => "gone",
        }
    }
}

impl Kept {
    pub(super) fn standing(&self) -> Standing {
        match (&self.file, &self.approved) {
            (None, _) => Standing::Gone,
            (Some((_, file)), Some(approved)) if *file == approved.text => Standing::Approved,
            (Some(_), Some(_)) => Standing::Changed,
            (Some((_, file)), None) if self.ended.as_ref() == Some(file) => Standing::Ended,
            (Some(_), None) => Standing::New,
        }
    }

    /// What is to run of it now.
    pub(super) fn runs(&self) -> Option<&Approved> {
        self.approved.as_ref().filter(|_| self.file.is_some())
    }

    /// Its text to show: what runs, else its file, else what ran.
    pub(super) fn text(&self) -> &str {
        let file = self.file.as_ref().map(|(_, text)| text.as_str());
        (self.runs().map(|approved| approved.text.as_str()))
            .or(file)
            .or(self.ended.as_deref())
            .unwrap_or_default()
    }
}

/// What a permanent rule may use.
pub(super) fn host() -> Host {
    let host = Host::new().step("notify", StepKind::new().needs("text").repeatable());
    #[cfg(feature = "daemon")]
    let host = host.step(super::session::KIND, super::session::kind());
    host
}

/// The rule in the file `name`.yml with this `text`.
pub(super) fn rule(name: &str, text: &str) -> Result<Rule, String> {
    let rule = Rule::from_yaml(text, &host()).map_err(|e| e.to_string())?;
    if rule.name() == name {
        return Ok(rule);
    }
    Err(format!(
        "the rule is `{0}` and its file {name}.yml: call the file {0}.yml",
        rule.name()
    ))
}

/// `name` can be a rule's: nothing in it means anything to a shell.
pub(super) fn is_name(name: &str) -> bool {
    let good = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
    !name.is_empty() && !name.starts_with('-') && name.chars().all(good)
}

/// The YAML files right in `dir`, by their names without the ending. None
/// when there is no such directory.
pub(super) fn yaml_files(dir: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        entries => entries.map_err(|e| at(dir, &e))?,
    };
    let mut files = BTreeMap::new();
    for entry in entries {
        let path = entry?.path();
        let yaml = is_yaml(&path) && path.is_file();
        let name = path.file_stem().and_then(OsStr::to_str);
        // An editor's own files beside it (`.#x.yml`) are no rules.
        if let Some(name) = name.filter(|name| yaml && !name.starts_with('.')) {
            files.insert(name.to_string(), path);
        }
    }
    Ok(files)
}

pub(super) fn is_yaml(path: &Path) -> bool {
    let ending = path.extension().and_then(OsStr::to_str);
    matches!(ending, Some("yml" | "yaml"))
}

pub(super) fn read(path: &Path) -> io::Result<String> {
    fs::read_to_string(path).map_err(|e| at(path, &e))
}

/// `error`, with the path it is about.
pub(super) fn at(path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// `found`, or None when it is not there: whatever listed it a moment ago.
fn there<T>(found: io::Result<T>) -> io::Result<Option<T>> {
    match found {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    }
}

fn copy(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.yml"))
}

fn gone(path: &Path) -> io::Result<()> {
    match there(fs::remove_file(path)) {
        Ok(_) => Ok(()),
        Err(error) => Err(at(path, &error)),
    }
}

/// `dir`, its user's alone where haest makes it.
pub(super) fn private_dir(dir: &Path) -> io::Result<()> {
    let made = DirBuilder::new().recursive(true).mode(0o700).create(dir);
    made.map_err(|e| at(dir, &e))
}

/// `text` at `path`, its user's alone, whole or not at all.
pub(super) fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let new = path.with_extension("new");
    let mut options = OpenOptions::new();
    let options = options.write(true).create(true).truncate(true).mode(0o600);
    (options.open(&new))
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&new, path))
        .map_err(|e| at(path, &e))
}

#[cfg(test)]
mod tests;
