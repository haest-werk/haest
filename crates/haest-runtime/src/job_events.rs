//! The background jobs' events, told to the host's [`Ui`].

use std::sync::Arc;

use haest_tools::{Job, JobEvents, JobOutput};

use crate::Ui;

/// What the job hub hears, handed to the UI: the running set, each piece of
/// output, each end. The automations that follow a job hear it too.
pub(crate) struct UiJobEvents<U> {
    pub(crate) ui: Arc<U>,
    #[cfg(feature = "automations")]
    pub(crate) followers: crate::automations::Followers,
}

impl<U: Ui + 'static> JobEvents for UiJobEvents<U> {
    fn on_change(&self, running: &[Job]) {
        self.ui.jobs_running(running);
    }

    fn on_output(&self, job: &Job, output: JobOutput<'_>) {
        if let JobOutput::Chunk(text) = output {
            self.ui.job_output(job, text);
            #[cfg(feature = "automations")]
            self.followers.printed(&job.id, text);
        }
    }

    fn on_exit(&self, job: &Job) {
        self.ui.job_ended(job);
        #[cfg(feature = "automations")]
        self.followers.ended(&job.id);
    }
}
