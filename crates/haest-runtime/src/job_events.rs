//! The background jobs' events, told to the host's [`Ui`].

use std::sync::Arc;

use haest_tools::{Job, JobEvents, JobOutput};

use crate::Ui;

/// What the job hub hears, handed to the UI: the running set, each piece of
/// output, each end.
pub(crate) struct UiJobEvents<U>(pub(crate) Arc<U>);

impl<U: Ui + 'static> JobEvents for UiJobEvents<U> {
    fn on_change(&self, running: &[Job]) {
        self.0.jobs_running(running);
    }

    fn on_output(&self, job: &Job, output: JobOutput<'_>) {
        if let JobOutput::Chunk(text) = output {
            self.0.job_output(job, text);
        }
    }

    fn on_exit(&self, job: &Job) {
        self.0.job_ended(job);
    }
}
