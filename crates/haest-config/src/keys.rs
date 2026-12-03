//! [`Keys`]: the environment a loader was given, as the source of the
//! provider keys.

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    panic::RefUnwindSafe,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use haest_core::KeySource;

use crate::{
    key_command,
    key_held::{Held, Runner},
};

/// What tells the time: the system's clock, or a test's. RefUnwindSafe so
/// `Keys` stays UnwindSafe, as it was when it held the variables alone.
type Clock = Arc<dyn Fn() -> SystemTime + Send + Sync + RefUnwindSafe>;

/// The prefix of haest's own name for a variable: `HAEST_ANTHROPIC_API_KEY`
/// is asked before `ANTHROPIC_API_KEY`.
const OWN: &str = "HAEST_";

/// The suffix of a variable that holds a command printing the value.
const COMMAND: &str = "_COMMAND";

/// The variables [`Loader::env`](crate::Loader::env) was given, as the source
/// of the provider keys: [`Loaded::keys`](crate::Loaded::keys).
///
/// A [`KeySource`], so it goes into the provider registry or haest-runtime's
/// `RuntimeInputs::with_keys` as it is. Its Debug output shows the names
/// only: a value is a key.
///
/// [`key`](Self::key) asks four places for a name such as
/// `ANTHROPIC_API_KEY`, and the first one that is set answers:
///
/// 1. `HAEST_ANTHROPIC_API_KEY`, so haest has a key of its own beside a
///    program that bills the plain one (Claude Code does);
/// 2. `HAEST_ANTHROPIC_API_KEY_COMMAND`, a command that prints it;
/// 3. `ANTHROPIC_API_KEY`;
/// 4. `ANTHROPIC_API_KEY_COMMAND`.
///
/// A name that starts with `HAEST_` is asked as it is, and its `_COMMAND`.
/// An empty value counts as unset, as every key source answers.
///
/// A command runs with `sh -c`, in these variables alone, the first time its
/// key is asked, and its answer is kept (each [`clone`](Clone::clone) shares
/// it). It prints the key itself, trimmed; or a JSON object,
/// `{"key": "...", "expires_at": ..., "renew_command": "..."}`, where
/// `expires_at` is Unix seconds or an RFC 3339 time (or `expires_in`,
/// seconds from now), `renew_command` is optional and an optional
/// `"version": 1` is the only version there is. A plain key that is a JWT
/// expires at its `exp`. A key with no expiry is kept for the process; one
/// that expires is renewed when it is asked for within a minute of its
/// expiry (or half its life, when that is shorter): its `renew_command`
/// runs, else the same command again. A renewal that fails keeps the key
/// until it expires and is tried again ten seconds later.
///
/// A command that fails, prints nothing (or JSON with no `key`) or outlasts
/// the [timeout](Self::with_command_timeout) answers None, and
/// [`why_none`](KeySource::why_none) says why: the place that was set
/// answers, even when it fails, so a later one (a key that may be another
/// program's) never stands in for it.
///
/// ```
/// use haest_config::Keys;
/// use haest_core::KeySource;
///
/// let keys: Keys = [
///     ("HAEST_ANTHROPIC_API_KEY_COMMAND", "echo sk-ant-example"),
///     ("ANTHROPIC_API_KEY", "a key Claude Code bills"),
///     ("OPENROUTER_API_KEY", "sk-or-example"),
///     ("EMPTY", ""),
/// ]
/// .into_iter()
/// .collect();
/// assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("sk-ant-example"));
/// assert_eq!(keys.key("OPENROUTER_API_KEY").as_deref(), Some("sk-or-example"));
/// assert_eq!(keys.get("ANTHROPIC_API_KEY"), Some("a key Claude Code bills"));
/// assert_eq!(keys.key("EMPTY"), None);
/// assert!(!format!("{keys:?}").contains("sk-"));
/// ```
#[derive(Clone)]
pub struct Keys {
    vars: BTreeMap<String, String>,
    /// Each command's answer by its variable: run once, renewed when due.
    ran: Arc<Mutex<HashMap<String, Held>>>,
    timeout: Duration,
    clock: Clock,
}

impl Keys {
    /// No variables: what a loader with no [`env`](crate::Loader::env) layer gives.
    pub fn new() -> Self {
        Self::default()
    }

    /// How long a key's command may run before it is stopped and its key
    /// counts as unreadable; 30 seconds unless set.
    #[must_use]
    pub fn with_command_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The variable `name` itself; None when it is not there or empty. No
    /// other place is asked: [`key`](Self::key) is the lookup.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.vars
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    /// The value for `name` from the first of its places that is set (the
    /// [type](Self) lists them): [`KeySource::key`] without the import.
    pub fn key(&self, name: &str) -> Option<String> {
        self.lookup(name).and_then(Result::ok)
    }

    /// Every variable's name, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.vars.keys().map(String::as_str)
    }

    /// Every variable, `(name, value)`, in name order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.vars.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// How many variables there are, empty ones included.
    pub fn len(&self) -> usize {
        self.vars.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
    }

    /// The first place of `name` that is set, and what it answers; None
    /// when none is.
    fn lookup(&self, name: &str) -> Option<Result<String, String>> {
        let own = (!name.starts_with(OWN)).then(|| format!("{OWN}{name}"));
        own.iter()
            .map(String::as_str)
            .chain([name])
            .find_map(|var| {
                if let Some(v) = self.get(var) {
                    return Some(Ok(v.to_string()));
                }
                let command_var = format!("{var}{COMMAND}");
                let command = self.get(&command_var)?;
                Some(self.run(&command_var, command))
            })
    }

    /// `command`'s key: run the first time `var` is asked, renewed when due.
    fn run(&self, var: &str, command: &str) -> Result<String, String> {
        let run = Runner {
            env: &self.vars,
            timeout: self.timeout,
            now: (self.clock)(),
        };
        // Held while it runs: two asks at once run it once.
        let mut ran = self.ran.lock().unwrap_or_else(|e| e.into_inner());
        ran.entry(var.to_string())
            .or_insert_with(|| Held::fetch(&run, var, command))
            .key(&run, var, command)
    }
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            vars: BTreeMap::new(),
            ran: Arc::default(),
            timeout: key_command::DEFAULT_TIMEOUT,
            clock: Arc::new(SystemTime::now),
        }
    }
}

/// The variables decide: two with the same ones are equal, whatever their
/// commands answered so far.
impl PartialEq for Keys {
    fn eq(&self, other: &Self) -> bool {
        self.vars == other.vars
    }
}

impl Eq for Keys {}

impl KeySource for Keys {
    fn key(&self, name: &str) -> Option<String> {
        Keys::key(self, name)
    }

    fn why_none(&self, name: &str) -> Option<String> {
        self.lookup(name).and_then(Result::err)
    }
}

impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Keys {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self {
            vars: iter
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            ..Self::default()
        }
    }
}

impl From<HashMap<String, String>> for Keys {
    fn from(vars: HashMap<String, String>) -> Self {
        vars.into_iter().collect()
    }
}

/// The names only: a value is a key.
impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Keys")
            .field(&self.names().collect::<Vec<_>>())
            .finish()
    }
}

#[cfg(test)]
impl Keys {
    /// These keys on a test's clock: an expiry comes when the test says.
    fn with_clock(
        mut self,
        now: impl Fn() -> SystemTime + Send + Sync + RefUnwindSafe + 'static,
    ) -> Self {
        self.clock = Arc::new(now);
        self
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
