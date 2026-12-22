//! What a program keeps of its rules on disk: where each stands, and its log.

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::de::DeserializeOwned;

use crate::{Entry, Saved};

/// A log longer than this, in bytes, makes room: it becomes the older one,
/// in the place of the one before.
const MAX_LOG: u64 = 1024 * 1024;

/// A directory with a file for each rule ([`Saved`]) and one for its log, in
/// JSON lines. Its files are for their user alone.
///
/// A program calls it from its [`Program`](crate::Program): [`save`],
/// [`record`] and, when a rule is over, [`remove`]; and hands
/// [`Runner::restore`](crate::Runner::restore) what [`load`] gives. What is
/// kept outlives the process, though not a power cut.
///
/// # Examples
///
/// ```
/// use haest_automations::{Effect, Engine, Host, Rule, Store};
///
/// # let dir = tempfile::tempdir()?;
/// # let dir = dir.path();
/// let store = Store::open(dir.join("rules"))?;
/// let yaml = "name: tick\non: { schedule: { every: 1h } }\nsteps: [{ run: date }]\n";
/// let mut engine = Engine::new();
/// for effect in engine.add(0, Rule::from_yaml(yaml, &Host::new())?) {
///     if let Effect::Save(saved) = effect {
///         store.save(&saved)?;
///     }
/// }
///
/// let kept = store.load()?;
/// assert_eq!(kept.rules[0].name(), "tick");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// [`save`]: Self::save
/// [`record`]: Self::record
/// [`remove`]: Self::remove
/// [`load`]: Self::load
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

/// What a [`Store`] holds.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Kept {
    /// The rules, by name.
    pub rules: Vec<Saved>,
    /// The files that do not read, each with why.
    pub unreadable: Vec<(PathBuf, io::Error)>,
}

impl Store {
    /// The one in `dir`, which is made when it is not there.
    ///
    /// # Errors
    ///
    /// `dir` cannot be made.
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        Ok(Self { dir })
    }

    /// Keep `saved` in the place of what was kept of its rule.
    ///
    /// # Errors
    ///
    /// It cannot be written; what was there before still is.
    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        let path = self.file(saved.name(), "json")?;
        let new = path.with_extension("new");
        let mut file =
            private(OpenOptions::new().write(true).create(true).truncate(true)).open(&new)?;
        file.write_all(&serde_json::to_vec(saved)?)?;
        fs::rename(new, path)
    }

    /// Everything that was kept.
    ///
    /// # Errors
    ///
    /// The directory cannot be read.
    pub fn load(&self) -> io::Result<Kept> {
        let mut kept = Kept::default();
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|ending| ending == "json") {
                match fs::read(&path).and_then(|text| Ok(serde_json::from_slice(&text)?)) {
                    Ok(saved) => kept.rules.push(saved),
                    Err(error) => kept.unreadable.push((path, error)),
                }
            }
        }
        kept.rules.sort_by(|a, b| a.name().cmp(b.name()));
        Ok(kept)
    }

    /// Forget where the rule `name` stood. Its log stays.
    ///
    /// # Errors
    ///
    /// What is there cannot be removed.
    pub fn remove(&self, name: &str) -> io::Result<()> {
        match fs::remove_file(self.file(name, "json")?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// Add `entry` to its rule's log.
    ///
    /// # Errors
    ///
    /// It cannot be written.
    pub fn record(&self, entry: &Entry) -> io::Result<()> {
        let path = self.file(&entry.rule, "log")?;
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        let open = || private(OpenOptions::new().append(true).create(true)).open(&path);
        let mut file: File = open()?;
        if file.metadata()?.len() + line.len() as u64 > MAX_LOG {
            fs::rename(&path, self.file(&entry.rule, "log.old")?)?;
            file = open()?;
        }
        file.write_all(&line)
    }

    /// The log of the rule `name`, oldest first: at least the last MiB of it.
    /// A line that does not read, as one of a newer version may not, is left
    /// out.
    ///
    /// # Errors
    ///
    /// It is there and cannot be read.
    pub fn log(&self, name: &str) -> io::Result<Vec<Entry>> {
        let mut all = lines(&self.file(name, "log.old")?)?;
        all.extend(lines(&self.file(name, "log")?)?);
        Ok(all)
    }

    /// The file of the rule `name` that ends in `ending`.
    fn file(&self, name: &str, ending: &str) -> io::Result<PathBuf> {
        let good = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
        if name.is_empty() || !name.chars().all(good) {
            let why = format!("`{name}` is no rule's name");
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        Ok(self.dir.join(format!("{name}.{ending}")))
    }
}

/// `options` for a file that is its user's alone.
fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options
}

fn lines<T: DeserializeOwned>(path: &Path) -> io::Result<Vec<T>> {
    let text = match fs::read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        text => text?,
    };
    let lines = text.split(|byte| *byte == b'\n');
    Ok(lines
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Effect, Engine, Host, Rule};

    fn saved(name: &str) -> Saved {
        let yaml = format!("name: {name}\non: workflow_dispatch\nsteps: [{{ run: date }}]\n");
        let rule = Rule::from_yaml(&yaml, &Host::new()).unwrap();
        let effects = Engine::new().add(0, rule).into_iter();
        let mut saves = effects.filter_map(|effect| match effect {
            Effect::Save(saved) => Some(saved),
            _ => None,
        });
        saves.next().unwrap()
    }

    fn entry(at: u64) -> Entry {
        serde_json::from_value(json!({ "at": at, "rule": "a", "what": "still_true" })).unwrap()
    }

    #[test]
    fn what_is_kept_comes_back_and_a_broken_file_does_not_hide_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("in/here")).unwrap();
        for name in ["b", "a"] {
            store.save(&saved(name)).unwrap();
            store.save(&saved(name)).unwrap();
        }
        fs::write(dir.path().join("in/here/c.json"), "{").unwrap();
        let kept = store.load().unwrap();
        assert_eq!(kept.rules, [saved("a"), saved("b")]);
        assert_eq!(kept.unreadable.len(), 1);

        store.remove("a").unwrap();
        store.remove("a").unwrap();
        assert_eq!(store.load().unwrap().rules, [saved("b")]);
    }

    #[test]
    fn a_log_keeps_its_end_and_does_not_grow_for_ever() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.log("a").unwrap(), []);
        let line = serde_json::to_vec(&entry(10_000)).unwrap().len() as u64 + 1;
        let many = MAX_LOG / line * 3;
        for at in 0..many {
            store.record(&entry(10_000 + at)).unwrap();
        }
        let log = store.log("a").unwrap();
        assert_eq!(log.last().unwrap().at, 10_000 + many - 1);
        assert!(log.len() as u64 >= MAX_LOG / line, "{}", log.len());
        assert!(log.windows(2).all(|two| two[0].at + 1 == two[1].at));
        let size: u64 = (fs::read_dir(dir.path()).unwrap())
            .map(|file| file.unwrap().metadata().unwrap().len())
            .sum();
        assert!(size <= 2 * MAX_LOG, "{size}");
    }

    #[test]
    fn a_name_is_no_way_out_of_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("rules")).unwrap();
        for name in ["../out", "a/b", "", "."] {
            assert!(store.remove(name).is_err(), "{name}");
            assert!(store.log(name).is_err(), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn its_files_are_their_user_s_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("rules")).unwrap();
        store.save(&saved("a")).unwrap();
        store.record(&entry(1)).unwrap();
        let mode = |path: &str| {
            let of = fs::metadata(dir.path().join(path)).unwrap();
            of.permissions().mode() & 0o777
        };
        assert_eq!(mode("rules"), 0o700);
        assert_eq!((mode("rules/a.json"), mode("rules/a.log")), (0o600, 0o600));
    }
}
