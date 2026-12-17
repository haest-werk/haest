//! The job wrapper's arguments: what the real workspace's detach gives it,
//! and what it takes back. ONE layout, written and read here.
//!
//! A contract between two binaries. A haest replaced on disk while it runs
//! starts whatever binary is at its path as the wrapper: after an upgrade
//! a newer wrapper gets this layout, after a downgrade an older one gets a
//! newer layout. So:
//!
//! - The [`NAMES`] are the layout's first arguments, in their order, for
//!   good: none is removed, moved or given another meaning.
//! - A new argument goes at the end, and has a default a wrapper takes
//!   when it is absent (the arguments of a haest before it): the job runs
//!   as it ran before the argument was added. Only the [`NAMES`] are
//!   required.
//! - A wrapper takes arguments past the ones it knows (a newer haest's) as
//!   no harm, and leaves them alone.
//!
//! Likewise the files: an older wrapper still running and a newer haest
//! that takes its job on talk only through the job's files, whose formats
//! are the detach module's contract.

use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use super::{JobWrapperError, Refusal};

/// How many times, 0.05 s apart (two seconds at most), the wrapper tries
/// the cut lock after the command ends before it writes the job's end
/// anyway: a cut holding the lock past that is the documented exception
/// (its truncation may still run until the wrapper kills the group).
pub(crate) const LOCK_TRIES: u32 = 40;

/// What a job is, as its wrapper gets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
    /// Where its end goes: an exit code, `expired` or `killed`.
    pub(crate) exit: PathBuf,
    /// The lease file its watching process rewrites to hold it.
    pub(crate) lease: PathBuf,
    /// How many of the watchdog's looks (one a second) the lease may stay
    /// the same before the job is ended.
    pub(crate) lease_looks: u64,
    /// The command, run as `bash -c` runs it.
    pub(crate) command: OsString,
    /// The output file, appended to.
    pub(crate) output: PathBuf,
    /// How big the output file grows before it is cut back (bytes).
    pub(crate) cap: u64,
    /// The cut count file; its lock dir is beside it (`<cuts>.lock`).
    pub(crate) cuts: PathBuf,
    /// How many times the end tries the cut lock.
    pub(crate) lock_tries: u32,
    /// The bash the command runs in.
    pub(crate) bash: PathBuf,
}

/// The required arguments' names, in their order: the first layout, kept
/// whole for good (the module's doc). An argument added later is not one
/// of them: it goes after them, with a default.
const NAMES: [&str; 9] = [
    "exit file",
    "lease file",
    "lease",
    "command",
    "output file",
    "cap",
    "cut count file",
    "lock tries",
    "bash",
];

impl Job {
    /// The arguments the wrapper takes for this job, in [`NAMES`]' order.
    pub(crate) fn to_args(&self) -> Vec<OsString> {
        vec![
            self.exit.clone().into(),
            self.lease.clone().into(),
            self.lease_looks.to_string().into(),
            self.command.clone(),
            self.output.clone().into(),
            self.cap.to_string().into(),
            self.cuts.clone().into(),
            self.lock_tries.to_string().into(),
            self.bash.clone().into(),
        ]
    }

    /// The job [`to_args`](Self::to_args) gave. More arguments than it
    /// knows are a newer haest's, and left alone.
    pub(crate) fn parse(args: &[OsString]) -> Result<Self, JobWrapperError> {
        let Ok([exit, lease, looks, command, output, cap, cuts, tries, bash]) =
            <&[OsString; NAMES.len()]>::try_from(args.get(..NAMES.len()).unwrap_or(args))
        else {
            return Err(JobWrapperError(Refusal::Arguments {
                expected: NAMES.len(),
                got: args.len(),
            }));
        };
        Ok(Self {
            exit: exit.into(),
            lease: lease.into(),
            lease_looks: number(NAMES[2], looks)?,
            command: command.clone(),
            output: output.into(),
            cap: number(NAMES[5], cap)?,
            cuts: cuts.into(),
            lock_tries: number(NAMES[7], tries)?,
            bash: bash.into(),
        })
    }

    /// The cut lock: a dir beside the count, held by whoever cuts or ends.
    pub(crate) fn lock(&self) -> PathBuf {
        let mut lock = self.cuts.clone().into_os_string();
        lock.push(".lock");
        lock.into()
    }

    /// The output file, opened to append (made, the owner's alone, if it
    /// went missing).
    pub(super) fn output(&self) -> io::Result<File> {
        open_output(&self.output)
    }
}

/// The output file at `path`, opened to append (made, the owner's alone,
/// if it is not there).
pub(super) fn open_output(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// Where a job's end and its output go, as far as its arguments say: what
/// a wrapper that refuses the job writes to.
pub(super) struct Ends {
    pub(super) exit: PathBuf,
    pub(super) output: PathBuf,
}

impl Ends {
    /// The exit and output files `args` name, when there are that many.
    pub(super) fn of(args: &[OsString]) -> Option<Self> {
        Some(Self {
            exit: args.first()?.into(),
            output: args.get(OUTPUT)?.into(),
        })
    }
}

/// Where the output file is among the [`NAMES`].
const OUTPUT: usize = 4;

/// `value`, the argument `name`, as a number.
fn number<T: std::str::FromStr>(
    name: &'static str,
    value: &OsString,
) -> Result<T, JobWrapperError> {
    value.to_str().and_then(|v| v.parse().ok()).ok_or_else(|| {
        JobWrapperError(Refusal::Number {
            name,
            value: value.clone(),
        })
    })
}
