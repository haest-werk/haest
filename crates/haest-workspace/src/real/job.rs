//! EXPERIMENTAL: the job wrapper, the process a detached job runs under
//! ([`run_job_wrapper`]), and how the real workspace starts it
//! ([`JobWrapper`]).
//!
//! One process per job: the command's parent, so it gets the command's
//! real exit status; the writer that appends the command's output to the
//! output file (a thread); and the watchdog that ends the job once its
//! lease runs out and cuts its output file back past its cap (a thread).
//! Once the command is started it never forks or execs again: a full
//! process table cannot stop its lease or its cap. What it does to the
//! job's files is in the real workspace's detach module, which it serves.

mod args;
mod end;
mod sys;
mod watchdog;

use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    path::PathBuf,
    process::{Command, ExitStatus},
    sync::mpsc,
    thread,
    time::Duration,
};

pub(crate) use args::{Job, LOCK_TRIES};

use watchdog::Watchdog;
#[cfg(test)]
pub(crate) use watchdog::{PANIC_MARK, WATCHDOG_FAILED};

/// EXPERIMENTAL: the program a detached job runs under, as
/// [`RealWorkspace::with_job_wrapper`](crate::RealWorkspace::with_job_wrapper)
/// takes it: `program`, its leading `args`, then the job's own arguments.
/// The program runs [`run_job_wrapper`] with the job's arguments, as the
/// `haest` command does for `haest --job-wrapper <args>`.
///
/// Make the leading arguments a flag the program's older builds refuse,
/// never a word: a job may start whatever build is at the path by then,
/// and an older one that reads a word as its input runs it.
///
/// ```
/// use haest_workspace::JobWrapper;
///
/// # fn main() -> std::io::Result<()> {
/// // This binary, which serves `<binary> --job-wrapper <args>` with
/// // `run_job_wrapper`.
/// let wrapper = JobWrapper::new(std::env::current_exe()?).with_args(["--job-wrapper"]);
/// # let _ = wrapper;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobWrapper {
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<OsString>,
}

impl JobWrapper {
    /// `program`, with no leading arguments: the job's arguments come
    /// first.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
        }
    }

    /// The arguments that go before the job's own (`--job-wrapper`).
    #[must_use]
    pub fn with_args(self, args: impl IntoIterator<Item = impl Into<OsString>>) -> Self {
        Self {
            args: args.into_iter().map(Into::into).collect(),
            ..self
        }
    }
}

/// Why [`run_job_wrapper`] did not run a job, as its message says: the
/// arguments are not the ones the real workspace's detach gives it, or
/// this process does not lead a process group of its own.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct JobWrapperError(Refusal);

/// [`JobWrapperError`]'s causes. Private: no caller acts on one; each says
/// itself.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    /// It was not given the arguments the detach gives it: it is not run
    /// by hand.
    #[error(
        "the job wrapper takes at least {expected} arguments, not {got}: the real workspace starts it"
    )]
    Arguments { expected: usize, got: usize },
    /// The argument `name` is not the number it must be.
    #[error("the job wrapper's {name} is not a number: {value:?}")]
    Number { name: &'static str, value: OsString },
    /// Its end kills its whole group, which would be its starter's.
    #[error("the job wrapper must lead a process group of its own: its end kills that group")]
    NotGroupLeader,
}

/// EXPERIMENTAL: runs this process as a detached job's wrapper, with the
/// arguments the real workspace's detach gives it (after the
/// [`JobWrapper`]'s own). A host whose
/// [`RealWorkspace`](crate::RealWorkspace) detaches jobs
/// ([`with_job_wrapper`](crate::RealWorkspace::with_job_wrapper)) serves
/// them with this, first thing in `main`, before it parses its command
/// line, starts a runtime or reads its config: the wrapper lives as long
/// as its job, so it should cost little memory.
///
/// Returns only when it cannot run the job (the arguments are not the
/// detach's, or this process does not lead its own process group). Where
/// the arguments name the job's exit and output files, it ends the job
/// first, as a command bash cannot run (126), and says why in its output:
/// the detach hands the wrapper no stderr. Once the job started it does
/// not return: its end kills its process group, this process included. It
/// blocks until then.
///
/// The arguments are positional: their first layout stays as it is, and
/// a new one goes at its end with a default for when it is absent. A
/// haest replaced on disk while it runs starts whatever binary is at its
/// path, with its own arguments.
///
/// ```no_run
/// use std::process::ExitCode;
///
/// fn main() -> ExitCode {
///     let mut args = std::env::args_os();
///     if args.nth(1).is_some_and(|a| a == "--job-wrapper") {
///         let why = haest_workspace::run_job_wrapper(args);
///         eprintln!("{why}");
///         return ExitCode::from(2);
///     }
///     // The host's own work.
///     ExitCode::SUCCESS
/// }
/// ```
#[must_use = "it returns only why it could not run the job"]
pub fn run_job_wrapper(args: impl IntoIterator<Item = OsString>) -> JobWrapperError {
    let args: Vec<OsString> = args.into_iter().collect();
    let refused = match Job::parse(&args) {
        Ok(job) if sys::leads_its_group() => run(&job),
        Ok(_) => JobWrapperError(Refusal::NotGroupLeader),
        Err(e) => e,
    };
    // No group is killed: this process may not lead one.
    if let Some(ends) = args::Ends::of(&args) {
        end::note(&ends.output, &refused.to_string());
        end::write_end(&ends.exit, "126");
    }
    refused
}

/// The job, run to its end, which kills this process's group.
fn run(job: &Job) -> ! {
    sys::set_signals();
    match Watchdog::start(job) {
        Ok(watchdog) => {
            let ran = run_command(job);
            end::end(job, ran.code, ran.writer, &watchdog)
        }
        // No watchdog, no lease: the command is not run at all.
        Err(e) => end::refused(job, "start the job's watchdog", &e),
    }
}

/// How the command ran: its exit code as bash gives it, and the writer
/// still copying what it printed, when there is one.
struct Ran {
    code: i32,
    writer: Option<mpsc::Receiver<()>>,
}

impl Ran {
    /// `what` failed with `e`: said in the output file where it can be,
    /// and the command's code is `code`.
    fn failed(
        job: &Job,
        what: &str,
        e: &io::Error,
        code: i32,
        writer: Option<mpsc::Receiver<()>>,
    ) -> Self {
        end::say(job, what, e);
        Self { code, writer }
    }
}

/// Runs the job's command as `bash -c` does, its output through a pipe to
/// a writer thread that appends it to the output file; where no pipe or
/// thread can be had, into the file itself. Waits for the command to end.
/// The command is spawned from this thread, which lives for the whole job
/// (see [`sys::command_signals`]).
fn run_command(job: &Job) -> Ran {
    let out = match job.output() {
        Ok(out) => out,
        Err(e) => return Ran::failed(job, "open the job's output file", &e, 126, None),
    };
    let mut cmd = Command::new(&job.bash);
    cmd.arg("-c").arg(&job.command);
    sys::command_signals(&mut cmd);
    let writer = match through_writer(&mut cmd, &out) {
        Ok(writer) => Some(writer),
        Err(_) => {
            if let Err(e) = into_file(&mut cmd, &out) {
                let what = "give the job's command its output";
                return Ran::failed(job, what, &e, 126, None);
            }
            None
        }
    };
    let child = cmd.spawn();
    // Our copies of the pipe's write end go now, so the writer reads the
    // pipe's end once the job's processes close theirs; the file is the
    // writer's from here.
    drop((cmd, out));
    match child.and_then(|mut c| c.wait()) {
        Ok(status) => Ran {
            code: code_of(status),
            writer,
        },
        Err(e) => {
            // As bash: 127 for a program not found, 126 for one not run.
            let code = if e.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
            Ran::failed(
                job,
                &format!("run {}", job.bash.display()),
                &e,
                code,
                writer,
            )
        }
    }
}

/// The command's stdout and stderr go to a pipe a writer thread appends to
/// `out`; the writer says on the receiver when the pipe ended.
fn through_writer(cmd: &mut Command, out: &File) -> io::Result<mpsc::Receiver<()>> {
    let (reader, writer) = io::pipe()?;
    let out = out.try_clone()?;
    let (done, ended) = mpsc::channel();
    thread::Builder::new()
        .name("haest-job-writer".into())
        .stack_size(STACK)
        .spawn(move || {
            copy(reader, out);
            let _ = done.send(());
        })?;
    cmd.stdout(writer.try_clone()?).stderr(writer);
    Ok(ended)
}

/// The command's stdout and stderr are `out` itself.
fn into_file(cmd: &mut Command, out: &File) -> io::Result<()> {
    cmd.stdout(out.try_clone()?).stderr(out.try_clone()?);
    Ok(())
}

/// The stack of each of the wrapper's threads: they hold a buffer on the
/// heap and call nothing deep.
pub(super) const STACK: usize = 64 * 1024;

/// How much of the pipe the writer moves at once.
const CHUNK: usize = 64 * 1024;

/// Appends what comes through `from` to `to` until the pipe ends. A write
/// that fails (a full disk) loses that chunk; the pipe is still read, so
/// the job is not killed by its own print.
fn copy(mut from: io::PipeReader, mut to: File) {
    let mut buf = vec![0; CHUNK];
    loop {
        match from.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                let _ = to.write_all(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

/// The exit code bash's `$?` gives for `status`: the code, or 128 plus the
/// signal that ended it.
fn code_of(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|s| 128 + s))
        .unwrap_or(126)
}

/// How long the end lets the pipe drain once the command ended: what it
/// left in its group may hold the pipe for good.
const DRAIN: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests;
