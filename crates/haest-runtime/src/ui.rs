//! What a host shows the human. The runtime decides WHAT happened; the [`Ui`]
//! decides how it looks (a terminal, a web panel, a log).

use std::sync::Arc;

use haest_core::{__private::counted, compaction::CompactionResult, task_board::Task};
use haest_tools::{Job, SubagentEvent};

/// PLUG POINT: how the human hears from a conversation.
///
/// The runtime calls it from whatever task it runs on, so it is `Send + Sync`
/// and should return quickly. A host implements the three levels; the rest
/// have defaults that fall back on them. The turn's own output (text, tool
/// calls, usage) does not come through here: it is the events
/// [`Agent::run`](haest_core::Agent::run) hands the host's sink.
///
/// ```
/// use haest_runtime::Ui;
///
/// /// Everything as a log line.
/// struct Log;
///
/// impl Ui for Log {
///     fn info(&self, text: &str) {
///         eprintln!("info: {text}");
///     }
///     fn warn(&self, text: &str) {
///         eprintln!("warn: {text}");
///     }
///     fn error(&self, text: &str) {
///         eprintln!("error: {text}");
///     }
/// }
/// ```
pub trait Ui: Send + Sync {
    /// A notice that needs nothing from the human: the conversation was
    /// compacted, a model was sent a lower effort than asked, a mod's notice.
    fn info(&self, text: &str);
    /// Something was skipped or held, and the run goes on: an MCP server did
    /// not start, attachments a model cannot read were withheld, the inbox
    /// holds turns until the human writes.
    fn warn(&self, text: &str);
    /// Something failed: a compaction, a write to the session file, a mod.
    fn error(&self, text: &str);

    /// What haest does under the hood; called only with the `debug` setting
    /// on. By default an [`info`](Self::info) line starting `[haest] `.
    fn debug(&self, text: &str) {
        self.info(&format!("[haest] {text}"));
    }

    /// A turn the human did not start arrived (a job ended, an agent wrote):
    /// its first line, cut short. By default an [`info`](Self::info) line.
    ///
    /// The text itself waits in the inbox
    /// ([`InboxQueue`](crate::InboxQueue)) for the host to run.
    fn arrival(&self, headline: &str) {
        self.info(headline);
    }

    /// The conversation was compacted, `manual` when the human's /compact
    /// asked for it. By default an [`info`](Self::info) line saying how many
    /// messages were kept; a host that tells a program says the rest.
    fn compacted(&self, result: &CompactionResult, _manual: bool) {
        self.info(&compacted_line(result));
    }

    /// The human's /compact started (`on`) or ended, however it ended: no
    /// turn runs meanwhile, and its summary call can take a minute, so a
    /// host shows it runs (a spinner). Ignored by default. One method that
    /// gets the state now, as [`subagents_running`](Self::subagents_running)
    /// does: a host cannot handle the start and miss the end.
    fn compacting(&self, _on: bool) {}

    /// A subagent's life, keyed by its id: started, a tool it ran, a guard
    /// notice, stopped. Ignored by default.
    fn subagent(&self, _id: &str, _event: &SubagentEvent) {}

    /// The subagents running now, each time that set changes: their ids (the
    /// `id` [`subagent`](Self::subagent) gets). Ignored by default.
    fn subagents_running(&self, _ids: &[String]) {}

    /// The background jobs running now, each time that set changes (the
    /// whole set, never a delta). Ignored by default.
    fn jobs_running(&self, _jobs: &[Job]) {}

    /// What a background job printed, as it arrives. Ignored by default.
    fn job_output(&self, _job: &Job, _text: &str) {}

    /// A background job ended: exited, or killed. Ignored by default.
    fn job_ended(&self, _job: &Job) {}

    /// The conversation's automations, each time one of them changes: every
    /// one, never a delta. Ignored by default.
    fn automations(&self, _all: &[AutomationState]) {}

    /// The conversation's task list, each time it changes, at the start of a
    /// resumed session that had one, and empty after a clear: the whole list,
    /// never a delta. Ignored by default.
    fn tasks(&self, _tasks: &[Task]) {}
}

/// An automation of the conversation ([`Ui::automations`]). haest may say
/// more of one in a minor release, so a host reads its fields and never
/// builds one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AutomationState {
    /// Its name.
    pub name: String,
    /// What it is for, as whoever made it says.
    pub description: Option<String>,
    /// It hears nothing until it is resumed.
    pub paused: bool,
    /// How many runs go on now.
    pub running: usize,
    /// How many runs it began.
    pub runs: u64,
    /// When its schedule or its poll is due next, in ms since the epoch.
    pub next: Option<u64>,
}

/// What the human is told of a compaction ([`Ui::compacted`]'s default).
pub(crate) fn compacted_line(result: &CompactionResult) -> String {
    format!(
        "Conversation compacted; kept the last {}.",
        counted(result.kept, "message")
    )
}

/// A UI the host shares is one: a host that keeps its UI for itself as well
/// hands [`build`](fn@crate::build) an `Arc` of it. Every call goes to the UI
/// inside, its own defaults included.
#[warn(clippy::missing_trait_methods)]
impl<T: Ui + ?Sized> Ui for Arc<T> {
    fn info(&self, text: &str) {
        (**self).info(text);
    }
    fn warn(&self, text: &str) {
        (**self).warn(text);
    }
    fn error(&self, text: &str) {
        (**self).error(text);
    }
    fn debug(&self, text: &str) {
        (**self).debug(text);
    }
    fn arrival(&self, headline: &str) {
        (**self).arrival(headline);
    }
    fn compacted(&self, result: &CompactionResult, manual: bool) {
        (**self).compacted(result, manual);
    }
    fn compacting(&self, on: bool) {
        (**self).compacting(on);
    }
    fn subagent(&self, id: &str, event: &SubagentEvent) {
        (**self).subagent(id, event);
    }
    fn subagents_running(&self, ids: &[String]) {
        (**self).subagents_running(ids);
    }
    fn jobs_running(&self, jobs: &[Job]) {
        (**self).jobs_running(jobs);
    }
    fn job_output(&self, job: &Job, text: &str) {
        (**self).job_output(job, text);
    }
    fn job_ended(&self, job: &Job) {
        (**self).job_ended(job);
    }
    fn automations(&self, all: &[AutomationState]) {
        (**self).automations(all);
    }
    fn tasks(&self, tasks: &[Task]) {
        (**self).tasks(tasks);
    }
}
