//! [`KeyCommand`]: a `<NAME>_COMMAND` variable and its answer as the
//! process keeps it: run once, renewed before it expires, and a failure run
//! again once a while has passed. Running it is key_process.rs.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    key_answer::{self, Answer},
    key_failure::KeyFailure,
    key_process::{self, LeftRunning, RunFailure},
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
        held.key(&Runner::new(env, timeout), &self.command)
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
        let run = Runner::new(env, timeout);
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

/// A moment on both clocks a key reads: the wall clock its expiry is in,
/// and the monotonic one a failure's wait counts on (a clock set back
/// never stretches it).
#[derive(Clone, Copy)]
struct When {
    wall: SystemTime,
    mono: Instant,
}

impl When {
    fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            mono: Instant::now(),
        }
    }

    /// `d` later on both clocks.
    fn after(self, d: Duration) -> Self {
        Self {
            wall: self.wall + d,
            mono: self.mono + d,
        }
    }
}

/// What a command runs with, and when the ask came.
struct Runner<'a> {
    env: &'a BTreeMap<String, String>,
    timeout: Duration,
    at: When,
}

impl<'a> Runner<'a> {
    /// An ask now. Made once the lock is held: a wait for another ask is
    /// not counted.
    fn new(env: &'a BTreeMap<String, String>, timeout: Duration) -> Self {
        Self {
            env,
            timeout,
            at: When::now(),
        }
    }

    /// `command`, run and its output read. An `expires_in` counts from the
    /// run's start; a key is checked, and a failure dated, at its end.
    fn answer(&self, command: &str) -> Result<Answer, Failure> {
        let started = Instant::now();
        let printed = key_process::run(command, self.env, self.timeout);
        let ended = self.at.after(started.elapsed());
        printed
            .and_then(|out| {
                key_answer::read(&out, self.at.wall..ended.wall).map_err(RunFailure::from)
            })
            .map_err(|failed| Failure {
                why: failed.why,
                ended,
                left_running: failed.left_running,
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

/// A run that failed: why, when it ended, and the output of what it left
/// running.
struct Failure {
    why: KeyFailure,
    ended: When,
    left_running: Option<LeftRunning>,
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
    /// expires, and after that `command` runs in its place (a refresh
    /// token revoked never comes back). With no key, `command` runs again
    /// once the last failure has waited [`RETRY_AFTER`].
    fn key(&mut self, run: &Runner<'_>, command: &str) -> Result<String, KeyFailure> {
        let now = run.at.wall;
        let next = match self {
            Self::Never => command,
            Self::Failed(failed) if failed.waits(run.at.mono) => return Err(failed.why.clone()),
            Self::Failed(_) => command,
            Self::Got { got, renewal } => {
                if let Some(failed) = renewal.as_ref().filter(|f| f.waits(run.at.mono)) {
                    return got.unless_expired(now, &failed.why);
                }
                if !got.due(now) {
                    return Ok(got.answer.key.clone());
                }
                match &got.answer.renew {
                    Some(renew) if renewal.is_none() || !got.expired(now) => renew,
                    _ => command,
                }
            }
        };
        match (run.answer(next), self) {
            (Ok(answer), held) => {
                let key = answer.key.clone();
                *held = Self::Got {
                    got: Got { answer, at: now },
                    renewal: None,
                };
                Ok(key)
            }
            (Err(failed), Self::Got { got, renewal }) => {
                let ended = failed.ended.wall;
                got.unless_expired(ended, &renewal.insert(failed).why)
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
            } => got.unless_expired(run.at.wall, &failed.why).err(),
            Self::Never | Self::Got { renewal: None, .. } => None,
        }
    }
}

impl Failure {
    /// Whether the next run still waits at `at`: until [`RETRY_AFTER`] has
    /// passed since this one ended, and while what it left running holds
    /// its output (no copies of a hung command pile up).
    fn waits(&self, at: Instant) -> bool {
        at < self.ended.mono + RETRY_AFTER || self.left_running.as_ref().is_some_and(|l| !l.ended())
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

    /// Whether it no longer works at `now`.
    fn expired(&self, now: SystemTime) -> bool {
        self.answer.expires_at.is_some_and(|t| now >= t)
    }

    /// The key, after its renewal failed (`why`): until it expires, then
    /// why there is none.
    fn unless_expired(&self, now: SystemTime, why: &KeyFailure) -> Result<String, KeyFailure> {
        if self.expired(now) {
            return Err(KeyFailure::Expired(Box::new(why.clone())));
        }
        Ok(self.answer.key.clone())
    }
}

#[cfg(test)]
#[path = "key_command_tests.rs"]
mod tests;
