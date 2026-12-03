//! A key command's answer as the process keeps it: run once, renewed
//! before it expires.

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use crate::{
    key_answer::{self, Answer},
    key_command,
};

/// How long before it expires a key is renewed: a minute, or half its life
/// when that is shorter.
const RENEW_BEFORE: Duration = Duration::from_secs(60);

/// After a renewal fails, how long until the next try: a failing command is
/// not run at every ask.
const RETRY_AFTER: Duration = Duration::from_secs(10);

/// What a command runs with, and when.
pub(crate) struct Runner<'a> {
    pub(crate) env: &'a BTreeMap<String, String>,
    pub(crate) timeout: Duration,
    pub(crate) now: SystemTime,
}

impl Runner<'_> {
    /// `command`, run and its output read.
    fn answer(&self, var: &str, command: &str) -> Result<Answer, String> {
        key_command::run(var, command, self.env, self.timeout)
            .and_then(|printed| key_answer::read(var, &printed, self.now))
    }
}

/// A command's answer, kept for the process.
pub(crate) enum Held {
    /// The command failed: the key stays unreadable, for this reason.
    Failed(String),
    /// A key, renewed when it is due.
    Got(Got),
}

/// A key a command printed.
pub(crate) struct Got {
    answer: Answer,
    /// When it was printed: its life counts from here.
    at: SystemTime,
    /// A renewal failed: none is tried again before this.
    retry_at: Option<SystemTime>,
    /// Why the last renewal failed.
    failure: Option<String>,
}

impl Held {
    /// `command`'s first answer.
    pub(crate) fn fetch(run: &Runner<'_>, var: &str, command: &str) -> Self {
        match run.answer(var, command) {
            Ok(answer) => Self::Got(Got::new(answer, run.now)),
            Err(why) => Self::Failed(why),
        }
    }

    /// The key at `run.now`, renewed first when it is due: by the answer's
    /// `renew_command`, else by `command` again. A renewal that fails keeps
    /// the key until it expires; after that the reason is the answer.
    pub(crate) fn key(
        &mut self,
        run: &Runner<'_>,
        var: &str,
        command: &str,
    ) -> Result<String, String> {
        let got = match self {
            Self::Failed(why) => return Err(why.clone()),
            Self::Got(got) => got,
        };
        if got.due(run.now) {
            let renew = got
                .answer
                .renew
                .clone()
                .unwrap_or_else(|| command.to_string());
            match run.answer(var, &renew) {
                Ok(fresh) => *got = Got::new(fresh, run.now),
                Err(why) => {
                    got.retry_at = Some(run.now + RETRY_AFTER);
                    got.failure = Some(why);
                }
            }
        }
        got.current(var, run.now)
    }
}

impl Got {
    fn new(answer: Answer, at: SystemTime) -> Self {
        Self {
            answer,
            at,
            retry_at: None,
            failure: None,
        }
    }

    /// Whether to renew it at `now`: it expires within [`RENEW_BEFORE`] (or
    /// half its life), and no failed renewal asked to wait.
    fn due(&self, now: SystemTime) -> bool {
        let Some(expires) = self.answer.expires_at else {
            return false;
        };
        if self.retry_at.is_some_and(|t| now < t) {
            return false;
        }
        let life = expires.duration_since(self.at).unwrap_or_default();
        now + RENEW_BEFORE.min(life / 2) >= expires
    }

    /// The key, unless it has expired by `now`: then why there is none.
    fn current(&self, var: &str, now: SystemTime) -> Result<String, String> {
        match (self.answer.expires_at, &self.failure) {
            (Some(t), Some(why)) if now >= t => {
                Err(format!("{why}; the key it printed before has expired"))
            }
            (Some(t), None) if now >= t => {
                Err(format!("{var}: the key its command printed has expired"))
            }
            _ => Ok(self.answer.key.clone()),
        }
    }
}

#[cfg(test)]
#[path = "key_held_tests.rs"]
mod tests;
