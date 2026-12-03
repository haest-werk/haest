//! [`KeyCommand`]: a `<NAME>_COMMAND` variable and its answer as the
//! process keeps it: run once, renewed before it expires, and a failure run
//! again once a while has passed. What to do at a moment is [`Held`], a
//! state that reads no clock and runs nothing; running it is
//! key_process.rs.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    key_answer::{self, Answer},
    key_failure::KeyFailure,
    key_process::{self, RunFailure},
};

/// How long before it expires a key is renewed: a minute, or half its life
/// when that is shorter.
const RENEW_BEFORE: Duration = Duration::from_mins(1);

/// After a run fails, how long from its end until the next: a failing
/// command is not run at every ask, nor never again.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// The longest a stopped run's leftovers hold the next run back, from its
/// end. Something that never closes the output (a helper started in the
/// background that inherited it) would otherwise hold it back for good: at
/// most one copy of a hung command starts in this time.
const LEFTOVERS_HOLD: Duration = Duration::from_mins(5);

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
        self.ask(&mut self.lock(), env, timeout)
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
        if matches!(*held, Held::Never) {
            // The first run; what it left is the answer.
            let _first = self.ask(&mut held, env, timeout);
        }
        held.why_none(SystemTime::now())
    }

    /// What `held` answers now, running what it says to. The clocks are read
    /// here, the ask's once the lock is held (a wait for another ask is not
    /// counted) and the run's end once it has ended.
    fn ask(
        &self,
        held: &mut Held,
        env: &BTreeMap<String, String>,
        timeout: Duration,
    ) -> Result<String, KeyFailure> {
        let at = When::now();
        let command = match held.next(at, &self.command) {
            Next::Answer(answer) => return answer,
            Next::Run(command) => command,
        };
        let printed = key_process::run(command, env, timeout);
        held.record(at, When::now(), printed)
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

/// What to do for an ask: answer it, or run a command first.
enum Next<'a> {
    Answer(Result<String, KeyFailure>),
    Run(&'a str),
}

/// A run that failed, and when it ended, on the clock its wait counts on.
struct Failure {
    run: RunFailure,
    ended: Instant,
}

/// A key a command printed, and when: its life counts from then.
struct Got {
    answer: Answer,
    at: SystemTime,
}

impl Held {
    /// What an ask at `at` gets. The first ask runs `command`. A key due for
    /// renewal is renewed first, by the answer's `renew_command`, else by
    /// `command` again; a renewal that fails keeps the key until it
    /// expires, and after that `command` runs in its place (a refresh
    /// token revoked never comes back). With no key, `command` runs again
    /// once the last failure has waited ([`Failure::waits`]).
    fn next<'a>(&'a self, at: When, command: &'a str) -> Next<'a> {
        let now = at.wall;
        match self {
            Self::Failed(failed) if failed.waits(at.mono) => {
                Next::Answer(Err(failed.run.why.clone()))
            }
            Self::Never | Self::Failed(_) => Next::Run(command),
            Self::Got { got, renewal } => {
                if let Some(failed) = renewal.as_ref().filter(|f| f.waits(at.mono)) {
                    return Next::Answer(got.unless_expired(now, &failed.run.why));
                }
                if !got.due(now) {
                    return Next::Answer(Ok(got.answer.key.clone()));
                }
                match &got.answer.renew {
                    Some(renew) if renewal.is_none() || !got.expired(now) => Next::Run(renew),
                    _ => Next::Run(command),
                }
            }
        }
    }

    /// What the run [`next`](Self::next) asked for at `at` printed, read and
    /// kept; it `ended` then. An `expires_in` counts from the ask, and a key
    /// is checked, and a failure dated, at the end.
    fn record(
        &mut self,
        at: When,
        ended: When,
        printed: Result<String, RunFailure>,
    ) -> Result<String, KeyFailure> {
        let read = printed
            .and_then(|out| key_answer::read(&out, at.wall..ended.wall).map_err(RunFailure::from));
        match (read, self) {
            (Ok(answer), held) => {
                let key = answer.key.clone();
                *held = Self::Got {
                    got: Got {
                        answer,
                        at: at.wall,
                    },
                    renewal: None,
                };
                Ok(key)
            }
            (Err(run), Self::Got { got, renewal }) => {
                let failed = renewal.insert(Failure {
                    run,
                    ended: ended.mono,
                });
                got.unless_expired(ended.wall, &failed.run.why)
            }
            (Err(run), held) => {
                let why = run.why.clone();
                *held = Self::Failed(Failure {
                    run,
                    ended: ended.mono,
                });
                Err(why)
            }
        }
    }

    /// Why there is no key at `now`, from what is held.
    fn why_none(&self, now: SystemTime) -> Option<KeyFailure> {
        match self {
            Self::Failed(failed) => Some(failed.run.why.clone()),
            Self::Got {
                got,
                renewal: Some(failed),
            } => got.unless_expired(now, &failed.run.why).err(),
            Self::Never | Self::Got { renewal: None, .. } => None,
        }
    }
}

impl Failure {
    /// Whether the next run still waits at `at`: until [`RETRY_AFTER`] has
    /// passed since this one ended, and while what it left running holds
    /// its output, up to [`LEFTOVERS_HOLD`] (at most one more copy of a hung
    /// command starts in that time).
    fn waits(&self, at: Instant) -> bool {
        let since = at.saturating_duration_since(self.ended);
        let left_running = || self.run.left_running.as_ref().is_some_and(|l| !l.ended());
        since < RETRY_AFTER || (since < LEFTOVERS_HOLD && left_running())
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
