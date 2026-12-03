//! A key command's answer as the process keeps it: run once, renewed
//! before it expires, and a failure run again once a while has passed.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
    time::{Duration, SystemTime},
};

use crate::{
    key_answer::{self, Answer},
    key_command,
    key_failure::KeyFailure,
};

/// How long before it expires a key is renewed: a minute, or half its life
/// when that is shorter.
const RENEW_BEFORE: Duration = Duration::from_mins(1);

/// After a run fails, how long until the next: a failing command is not run
/// at every ask, nor never again.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// One `<NAME>_COMMAND` variable: its command, and what it answered so far.
pub(crate) struct KeyCommand {
    command: String,
    /// Locked while the command runs, as single-flight: two asks at once
    /// run it once, and only asks for this key wait. None until it ran.
    held: Mutex<Option<Held>>,
}

impl KeyCommand {
    pub(crate) fn new(command: String) -> Self {
        Self {
            command,
            held: Mutex::new(None),
        }
    }

    /// The key, the command run first when it has not run yet, is due for
    /// renewal, or failed and has waited long enough.
    pub(crate) fn key(
        &self,
        env: &BTreeMap<String, String>,
        timeout: Duration,
    ) -> Result<String, KeyFailure> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        // Read once the lock is held: a wait for another ask is not counted.
        let run = Runner {
            env,
            timeout,
            now: SystemTime::now(),
        };
        held.get_or_insert_with(|| Held::fetch(&run, &self.command))
            .key(&run, &self.command)
    }
}

/// What a command runs with, and when.
struct Runner<'a> {
    env: &'a BTreeMap<String, String>,
    timeout: Duration,
    now: SystemTime,
}

impl Runner<'_> {
    /// `command`, run and its output read.
    fn answer(&self, command: &str) -> Result<Answer, KeyFailure> {
        key_command::run(command, self.env, self.timeout)
            .and_then(|printed| key_answer::read(&printed, self.now))
    }
}

/// A command's answer, as the process keeps it.
enum Held {
    /// No key: the last run failed.
    Failed(Failure),
    /// A key; `renewal` is why its last renewal failed, while the next one
    /// waits.
    Got { got: Got, renewal: Option<Failure> },
}

/// A run that failed: why, and from when the next may run.
struct Failure {
    why: KeyFailure,
    retry_at: SystemTime,
}

/// A key a command printed, and when: its life counts from then.
struct Got {
    answer: Answer,
    at: SystemTime,
}

impl Held {
    /// `command`'s first answer.
    fn fetch(run: &Runner<'_>, command: &str) -> Self {
        match run.answer(command) {
            Ok(answer) => Self::got(answer, run.now),
            Err(why) => Self::Failed(Failure::new(why, run.now)),
        }
    }

    fn got(answer: Answer, at: SystemTime) -> Self {
        Self::Got {
            got: Got { answer, at },
            renewal: None,
        }
    }

    /// The key at `run.now`. A key due for renewal is renewed first, by the
    /// answer's `renew_command`, else by `command` again; a renewal that
    /// fails keeps the key until it expires. With no key, `command` runs
    /// again once the last failure has waited [`RETRY_AFTER`].
    fn key(&mut self, run: &Runner<'_>, command: &str) -> Result<String, KeyFailure> {
        let next = match self {
            Self::Failed(failed) if failed.waits(run.now) => return Err(failed.why.clone()),
            Self::Failed(_) => command,
            Self::Got { got, renewal } => {
                if let Some(failed) = renewal.as_ref().filter(|f| f.waits(run.now)) {
                    return got.unless_expired(run.now, failed);
                }
                if !got.due(run.now) {
                    return Ok(got.answer.key.clone());
                }
                got.answer.renew.as_deref().unwrap_or(command)
            }
        };
        let ran = run.answer(next);
        match (ran, self) {
            (Ok(answer), held) => {
                let key = answer.key.clone();
                *held = Self::got(answer, run.now);
                Ok(key)
            }
            (Err(why), Self::Failed(failed)) => {
                *failed = Failure::new(why, run.now);
                Err(failed.why.clone())
            }
            (Err(why), Self::Got { got, renewal }) => {
                got.unless_expired(run.now, renewal.insert(Failure::new(why, run.now)))
            }
        }
    }
}

impl Failure {
    fn new(why: KeyFailure, now: SystemTime) -> Self {
        Self {
            why,
            retry_at: now + RETRY_AFTER,
        }
    }

    /// Whether the next run still waits at `now`.
    fn waits(&self, now: SystemTime) -> bool {
        now < self.retry_at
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

    /// The key, after its renewal `failed`: until it expires, then why
    /// there is none.
    fn unless_expired(&self, now: SystemTime, failed: &Failure) -> Result<String, KeyFailure> {
        match self.answer.expires_at {
            Some(t) if now >= t => Err(KeyFailure::Expired(Box::new(failed.why.clone()))),
            _ => Ok(self.answer.key.clone()),
        }
    }
}

#[cfg(test)]
#[path = "key_held_tests.rs"]
mod tests;
