//! A key command's answer as the process keeps it: run once, renewed
//! before it expires, and a failure run again once a while has passed.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    key_answer::{self, Answer},
    key_command,
    key_failure::KeyFailure,
};

/// How long before it expires a key is renewed: a minute, or half its life
/// when that is shorter.
const RENEW_BEFORE: Duration = Duration::from_mins(1);

/// After a run fails, how long from its end until the next: a failing
/// command is not run at every ask, nor never again.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// One `<NAME>_COMMAND` variable: its command, and what it answered so far.
pub(crate) struct KeyCommand {
    command: String,
    /// Locked while the command runs, as single-flight: two asks at once
    /// run it once, and only asks for this key wait.
    held: Mutex<Held>,
}

impl KeyCommand {
    pub(crate) fn new(command: String) -> Self {
        Self {
            command,
            held: Mutex::new(Held::Never),
        }
    }

    /// The key, the command run first when it has not run yet, is due for
    /// renewal, or failed and has waited long enough.
    pub(crate) fn key(
        &self,
        env: &BTreeMap<String, String>,
        timeout: Duration,
    ) -> Result<String, KeyFailure> {
        let mut held = self.lock();
        held.key(&Runner::now(env, timeout), &self.command)
    }

    /// Why there is no key now, from what the last run left: None while
    /// there is one. The command runs only if it never ran; asking why never
    /// runs it again, so the answer is the one [`key`](Self::key) gave.
    pub(crate) fn why_none(
        &self,
        env: &BTreeMap<String, String>,
        timeout: Duration,
    ) -> Option<KeyFailure> {
        let mut held = self.lock();
        let run = Runner::now(env, timeout);
        if matches!(*held, Held::Never) {
            // The first run; what it left is the answer.
            let _first = held.key(&run, &self.command);
        }
        held.why_none(&run)
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a command runs with, and when: the wall clock a key's expiry is
/// in, and the monotonic one a failure's wait counts on (a clock set back
/// never stretches it).
struct Runner<'a> {
    env: &'a BTreeMap<String, String>,
    timeout: Duration,
    now: SystemTime,
    at: Instant,
}

impl<'a> Runner<'a> {
    /// A run now. Read once the lock is held: a wait for another ask is
    /// not counted.
    fn now(env: &'a BTreeMap<String, String>, timeout: Duration) -> Self {
        Self {
            env,
            timeout,
            now: SystemTime::now(),
            at: Instant::now(),
        }
    }

    /// `command`, run and its output read; a failure waits
    /// [`RETRY_AFTER`] from when the run ended.
    fn answer(&self, command: &str) -> Result<Answer, Failure> {
        let started = Instant::now();
        key_command::run(command, self.env, self.timeout)
            .and_then(|printed| key_answer::read(&printed, self.now))
            .map_err(|why| Failure {
                why,
                retry_at: self.at + started.elapsed() + RETRY_AFTER,
            })
    }
}

/// A command's answer, as the process keeps it.
enum Held {
    /// The command has not run yet.
    Never,
    /// No key: the last run failed.
    Failed(Failure),
    /// A key; `renewal` is why its last renewal failed, while the next one
    /// waits.
    Got { got: Got, renewal: Option<Failure> },
}

/// A run that failed: why, and from when the next may run.
struct Failure {
    why: KeyFailure,
    retry_at: Instant,
}

/// A key a command printed, and when: its life counts from then.
struct Got {
    answer: Answer,
    at: SystemTime,
}

impl Held {
    /// The key at `run`'s time. The first ask runs `command`. A key due for
    /// renewal is renewed first, by the answer's `renew_command`, else by
    /// `command` again; a renewal that fails keeps the key until it
    /// expires. With no key, `command` runs again once the last failure has
    /// waited [`RETRY_AFTER`].
    fn key(&mut self, run: &Runner<'_>, command: &str) -> Result<String, KeyFailure> {
        let next = match self {
            Self::Never => command,
            Self::Failed(failed) if failed.waits(run.at) => return Err(failed.why.clone()),
            Self::Failed(_) => command,
            Self::Got { got, renewal } => {
                if let Some(failed) = renewal.as_ref().filter(|f| f.waits(run.at)) {
                    return got.unless_expired(run.now, &failed.why);
                }
                if !got.due(run.now) {
                    return Ok(got.answer.key.clone());
                }
                got.answer.renew.as_deref().unwrap_or(command)
            }
        };
        match (run.answer(next), self) {
            (Ok(answer), held) => {
                let key = answer.key.clone();
                *held = Self::Got {
                    got: Got {
                        answer,
                        at: run.now,
                    },
                    renewal: None,
                };
                Ok(key)
            }
            (Err(failed), Self::Got { got, renewal }) => {
                got.unless_expired(run.now, &renewal.insert(failed).why)
            }
            (Err(failed), held) => {
                let why = failed.why.clone();
                *held = Self::Failed(failed);
                Err(why)
            }
        }
    }

    /// Why there is no key at `run`'s time, from what is held; nothing runs.
    fn why_none(&self, run: &Runner<'_>) -> Option<KeyFailure> {
        match self {
            Self::Failed(failed) => Some(failed.why.clone()),
            Self::Got {
                got,
                renewal: Some(failed),
            } => got.unless_expired(run.now, &failed.why).err(),
            Self::Never | Self::Got { renewal: None, .. } => None,
        }
    }
}

impl Failure {
    /// Whether the next run still waits at `at`.
    fn waits(&self, at: Instant) -> bool {
        at < self.retry_at
    }
}

impl Got {
    /// Whether to renew it at `now`: it expires within [`RENEW_BEFORE`], or
    /// half its life. One that has expired is always due.
    fn due(&self, now: SystemTime) -> bool {
        let Some(expires) = self.answer.expires_at else {
            return false;
        };
        let life = expires.duration_since(self.at).unwrap_or_default();
        now + RENEW_BEFORE.min(life / 2) >= expires
    }

    /// The key, after its renewal failed (`why`): until it expires, then
    /// why there is none.
    fn unless_expired(&self, now: SystemTime, why: &KeyFailure) -> Result<String, KeyFailure> {
        match self.answer.expires_at {
            Some(t) if now >= t => Err(KeyFailure::Expired(Box::new(why.clone()))),
            _ => Ok(self.answer.key.clone()),
        }
    }
}

#[cfg(test)]
#[path = "key_held_tests.rs"]
mod tests;
