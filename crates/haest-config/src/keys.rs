//! [`Keys`]: the environment a loader was given, as the source of the
//! provider keys.

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::Arc,
    time::Duration,
};

use haest_core::KeySource;

use crate::{key_command, key_held::KeyCommand};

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
/// The two `_COMMAND` places are asked only once the host turned commands
/// on with [`with_commands`](Self::with_commands), saying the variables are
/// the user's own: [`Loader::env`](crate::Loader::env) does. Until then a
/// `_COMMAND` variable is a value like any other, and nothing runs.
///
/// A command runs with `sh -c`, in these variables alone, the first time its
/// key is asked, and its answer is kept (each [`clone`](Clone::clone) shares
/// it). Asking blocks while it runs, up to the
/// [timeout](Self::with_command_timeout); only asks for the same key wait
/// for it. It prints the key itself, trimmed; or a JSON object,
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
/// the timeout answers None, and [`why_none`](KeySource::why_none) says why:
/// the place that was set answers, even when it fails, so a later one (a
/// key that may be another program's) never stands in for it. The command
/// runs again at an ask ten seconds or more later.
///
/// ```
/// use haest_config::Keys;
/// use haest_core::KeySource;
///
/// let keys = [
///     ("HAEST_ANTHROPIC_API_KEY_COMMAND", "echo sk-ant-example"),
///     ("ANTHROPIC_API_KEY", "a key Claude Code bills"),
///     ("OPENROUTER_API_KEY", "sk-or-example"),
///     ("EMPTY", ""),
/// ]
/// .into_iter()
/// .collect::<Keys>()
/// .with_commands(true);
/// assert_eq!(keys.key("ANTHROPIC_API_KEY").as_deref(), Some("sk-ant-example"));
/// assert_eq!(keys.key("OPENROUTER_API_KEY").as_deref(), Some("sk-or-example"));
/// assert_eq!(keys.get("ANTHROPIC_API_KEY"), Some("a key Claude Code bills"));
/// assert_eq!(keys.key("EMPTY"), None);
/// assert!(!format!("{keys:?}").contains("sk-"));
/// ```
#[derive(Clone)]
pub struct Keys {
    vars: BTreeMap<String, String>,
    /// Each set `_COMMAND` variable's command and its answer so far. Shared
    /// by every clone (the `Arc`), so a command runs once however many ask;
    /// a lock each, so a slow command holds up only its own key.
    commands: Arc<BTreeMap<String, KeyCommand>>,
    timeout: Duration,
    run_commands: bool,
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

    /// Whether a `<NAME>_COMMAND` variable runs, with `sh -c`, for its key
    /// ([the type](Self) says how); off unless set. Turn it on only for
    /// variables the user set (the process's own environment, as
    /// [`Loader::env`](crate::Loader::env) has them): with it on, each
    /// value is a command run as the user.
    #[must_use]
    pub fn with_commands(mut self, run: bool) -> Self {
        self.run_commands = run;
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
                if !self.run_commands {
                    return None;
                }
                let var = format!("{var}{COMMAND}");
                let key = self.commands.get(&var)?.key(&self.vars, self.timeout);
                Some(key.map_err(|why| format!("{var}: {why}")))
            })
    }
}

impl Default for Keys {
    fn default() -> Self {
        std::iter::empty::<(String, String)>().collect()
    }
}

/// The variables, the command timeout and whether commands run decide: two
/// with the same are equal, whatever their commands answered so far.
impl PartialEq for Keys {
    fn eq(&self, other: &Self) -> bool {
        self.vars == other.vars
            && self.timeout == other.timeout
            && self.run_commands == other.run_commands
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
        let vars: BTreeMap<String, String> = iter
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        let commands = vars
            .iter()
            .filter(|(name, command)| name.ends_with(COMMAND) && !command.is_empty())
            .map(|(name, command)| (name.clone(), KeyCommand::new(command.clone())))
            .collect();
        Self {
            vars,
            commands: Arc::new(commands),
            timeout: key_command::DEFAULT_TIMEOUT,
            run_commands: false,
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
        let names = fmt::from_fn(|f| f.debug_list().entries(self.names()).finish());
        f.debug_tuple("Keys").field(&names).finish()
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
