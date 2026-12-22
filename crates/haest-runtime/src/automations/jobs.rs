//! A rule's `job` trigger: what a background job prints and how it ends,
//! as the job hub tells it, handed to the rules that follow the job.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// News of a job.
pub(super) enum News {
    Printed(String),
    Ended,
}

/// Who follows which job, by its id.
type Following = Vec<(String, UnboundedSender<News>)>;

/// Who follows which job. Every clone is the one list.
#[derive(Clone, Default)]
pub(crate) struct Followers(Arc<Mutex<Following>>);

impl Followers {
    /// What job `id` does from now on.
    pub(super) fn follow(&self, id: &str) -> UnboundedReceiver<News> {
        let (tx, news) = unbounded_channel();
        self.with(|all| all.push((id.to_string(), tx)));
        news
    }

    pub(crate) fn printed(&self, job: &str, text: &str) {
        self.tell(job, || News::Printed(text.to_string()));
    }

    pub(crate) fn ended(&self, job: &str) {
        self.tell(job, || News::Ended);
    }

    /// One who does not listen any more is let go.
    fn tell(&self, job: &str, news: impl Fn() -> News) {
        self.with(|all| all.retain(|(id, tx)| id != job || tx.send(news()).is_ok()));
    }

    fn with(&self, change: impl FnOnce(&mut Following)) {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// Each line of `news`, up to the job's end. A job still `running` when it
/// was followed says its end after the last it printed; one that had ended
/// may never say it again, so what is there is all.
pub(super) async fn hear(
    mut news: UnboundedReceiver<News>,
    running: bool,
    mut line: impl FnMut(&str),
) {
    let mut split = Splitter::default();
    loop {
        let next = if running {
            news.recv().await
        } else {
            news.try_recv().ok()
        };
        match next {
            Some(News::Printed(text)) => split.push(&text, &mut line),
            Some(News::Ended) | None => break,
        }
    }
    split.finish(line);
}

/// Chunks of output made whole lines.
#[derive(Default)]
pub(super) struct Splitter(String);

/// A line longer than this is handed on in pieces.
const MAX_LINE: usize = 64 * 1024;

impl Splitter {
    pub(super) fn push(&mut self, chunk: &str, mut line: impl FnMut(&str)) {
        self.0.push_str(chunk);
        while let Some(end) = self.0.find('\n') {
            line(self.0[..end].trim_end_matches('\r'));
            self.0.drain(..=end);
        }
        if self.0.len() > MAX_LINE {
            self.finish(line);
        }
    }

    /// What came after the last line's end.
    pub(super) fn finish(&mut self, mut line: impl FnMut(&str)) {
        let rest = std::mem::take(&mut self.0);
        if !rest.is_empty() {
            line(&rest);
        }
    }
}
