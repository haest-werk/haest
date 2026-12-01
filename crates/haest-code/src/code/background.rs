//! Code programs that run in the background: a Code tool with a host's
//! [`BackgroundCode`] ([`CodeTool::with_background`](super::CodeTool::with_background))
//! takes `run_in_background`, returns the program's id at once, and hands
//! what the program printed to the host when it ends. [`StopCodeTool`]
//! stops one.

use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

use async_trait::async_trait;
use haest_core::{
    ledger::Ledger,
    messages::Usage,
    run::Recorder,
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, req_str},
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::resume::Inner;

/// The most Code programs that run in the background at once: fewer than
/// [`MAX_ENGINES`](crate::MAX_ENGINES), so a foreground run and the mod
/// files still find an engine while they run.
pub const MAX_BACKGROUND_PROGRAMS: usize = 2;

/// What a host gives the Code tool for programs that run in the background
/// (`run_in_background`): how long each may run, and where its result goes
/// (`deliver`: the host's inbox, as a message for the model). A cheap
/// handle: every clone is the same table.
///
/// A program runs on its own: not under the turn that started it (its
/// stop, its caps, its wind-down), but its own deadline and
/// [`stop`](Self::stop). At most [`MAX_BACKGROUND_PROGRAMS`] run at once;
/// one more is refused. A program that ends on its own (it finished,
/// failed or hit its deadline) is delivered; one stopped is not.
///
/// ```
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), haest_core::BoxError> {
/// use std::{sync::{Arc, Mutex}, time::Duration};
///
/// use haest_code::{BackgroundCode, CodeTool};
/// use haest_core::{ShutWorkspace, Tool, ToolContext, Tools, tool::input};
/// use serde_json::json;
///
/// let inbox = Arc::new(Mutex::new(Vec::<String>::new()));
/// let heard = inbox.clone();
/// let background = BackgroundCode::new(Duration::from_secs(60), move |text| {
///     heard.lock().unwrap().push(text);
/// });
/// let code = CodeTool::new(Vec::<String>::new(), Tools::new()).with_background(background.clone());
/// let call = input(json!({ "code": "return 6 * 7", "run_in_background": true }))?;
/// let started = code.execute(call, &ToolContext::new("/", ShutWorkspace)).await?;
/// assert!(started.content.contains("c1"));
///
/// background.stopped().await;
/// let said = inbox.lock().unwrap().join("\n");
/// assert!(said.starts_with("[Code program c1 finished]") && said.contains("→ 42"), "{said}");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct BackgroundCode(Arc<Shared>);

struct Shared {
    timeout: Duration,
    deliver: Box<dyn Fn(String) + Send + Sync>,
    /// Where a program's own tool spend is charged ([`BackgroundCode::with_ledger`]).
    ledger: OnceLock<Ledger>,
    table: Mutex<Table>,
    changed: Notify,
}

#[derive(Default)]
struct Table {
    /// The last id given: `c1`, `c2`, ...
    last: usize,
    running: Vec<Program>,
    /// In a durable run: what a program printed, delivered and not taken
    /// in yet ([`BackgroundCode::taken_in`]).
    owed: Vec<Owed>,
}

/// A durable program's result, delivered and not taken in yet.
struct Owed {
    id: String,
    text: String,
    /// Where its Code call records.
    record: Recorder,
}

struct Program {
    id: String,
    stop: CancellationToken,
    /// Where its Code call records: off outside a durable run.
    record: Recorder,
}

impl Program {
    /// Done with for good: no resume takes it on again. Noted, landing with
    /// the run's next record (a host's flush before it exits).
    fn end(&self) {
        end(&self.id, &self.record);
    }
}

/// Program `id`, whose call records with `record`, is done with: noted.
fn end(id: &str, record: &Recorder) {
    let _ = record.note(&Inner::BackgroundEnd {
        program: id.to_string(),
    });
}

impl fmt::Debug for BackgroundCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackgroundCode")
            .field("timeout", &self.0.timeout)
            .field("running", &self.running())
            .finish_non_exhaustive()
    }
}

/// A program's place in the table, given back however its task ends:
/// delivered, stopped, or a panic.
pub(super) struct Seat {
    code: BackgroundCode,
    id: String,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.code.table().running.retain(|p| p.id != self.id);
        self.code.0.changed.notify_waiters();
    }
}

impl BackgroundCode {
    /// Programs that run at most `timeout` each, what each printed handed to
    /// `deliver` when it ends on its own. `deliver` should return at once:
    /// it is called from the program's task.
    pub fn new(timeout: Duration, deliver: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Shared {
            timeout,
            deliver: Box::new(deliver),
            ledger: OnceLock::new(),
            table: Mutex::default(),
            changed: Notify::new(),
        }))
    }

    /// What a program's tools spent of their own (an image model's bill:
    /// [`ToolOutput::cost_usd`]) charged to `ledger` when it ends, as the
    /// loop charges a foreground call's when its turn takes the result. A
    /// subagent's spend is on the ledger already. Without one it is charged
    /// nowhere. The first ledger given stays.
    #[must_use]
    pub fn with_ledger(self, ledger: Ledger) -> Self {
        let _ = self.0.ledger.set(ledger);
        self
    }

    /// How long one program may run, the deadline it gets when its call
    /// asks for none and the longest it may ask for.
    pub fn timeout(&self) -> Duration {
        self.0.timeout
    }

    /// The ids of the programs running now, oldest first.
    pub fn running(&self) -> Vec<String> {
        self.table().running.iter().map(|p| p.id.clone()).collect()
    }

    /// No program runs: none started, or every one has ended and its result
    /// is delivered.
    pub fn idle(&self) -> bool {
        self.table().running.is_empty()
    }

    /// Stop program `id`: its run ends at once, and its result is not
    /// delivered. What its calls did stays done. False when no program of
    /// that id runs. In a durable run it is done with for good: no resume
    /// takes it on again.
    pub fn stop(&self, id: &str) -> bool {
        let table = self.table();
        let Some(p) = table.running.iter().find(|p| p.id == id) else {
            return false;
        };
        p.end();
        p.stop.cancel();
        true
    }

    /// Stop every program running ([`stop`](Self::stop)); how many there
    /// were. In a durable run each is done with for good, and so is every
    /// result delivered and not taken in yet: no resume takes one on again.
    pub fn stop_all(&self) -> usize {
        let mut table = self.table();
        for p in &table.running {
            p.end();
            p.stop.cancel();
        }
        for owed in std::mem::take(&mut table.owed) {
            end(&owed.id, &owed.record);
        }
        table.running.len()
    }

    /// EXPERIMENTAL: suspend every program running, to be taken on when the
    /// durable run is resumed ([`CodeTool::adopt`](super::CodeTool::adopt)):
    /// stopped as [`stop`](Self::stop) stops it, but not done with, and a
    /// result delivered and not taken in stays owed, so the resume runs it
    /// again. One outside a durable run is stopped for good. Returns how
    /// many ran.
    pub fn suspend_all(&self) -> usize {
        let table = self.table();
        for p in &table.running {
            p.stop.cancel();
        }
        table.running.len()
    }

    /// EXPERIMENTAL: what main took in (a user message's text): a durable
    /// program's result it holds is done with now, so no resume runs it
    /// again; until then (a turn suspended before main read it), a resume
    /// does. A host with durable turns calls it for each of main's user
    /// messages.
    pub fn taken_in(&self, text: &str) {
        let done: Vec<Owed> = {
            let mut table = self.table();
            let (done, owed) = std::mem::take(&mut table.owed)
                .into_iter()
                .partition(|o| text.contains(&o.text));
            table.owed = owed;
            done
        };
        for owed in done {
            end(&owed.id, &owed.record);
        }
    }

    /// Resolves once no program runs ([`idle`](Self::idle)).
    pub async fn stopped(&self) {
        loop {
            let changed = self.0.changed.notified();
            if self.idle() {
                return;
            }
            changed.await;
        }
    }

    /// The table. Held only to read or change it, never across a call, so
    /// a poisoned lock is a bug here.
    fn table(&self) -> MutexGuard<'_, Table> {
        self.0
            .table
            .lock()
            .expect("the background programs' lock poisoned")
    }

    /// A seat for a new program whose call records with `record`: its id
    /// and its stop. Err when [`MAX_BACKGROUND_PROGRAMS`] run already.
    pub(super) fn start(&self, record: Recorder) -> Result<(Seat, CancellationToken), String> {
        let mut table = self.table();
        if table.running.len() >= MAX_BACKGROUND_PROGRAMS {
            let ids: Vec<String> = table.running.iter().map(|p| p.id.clone()).collect();
            return Err(format!(
                "{} Code programs run in the background ({}), at most {MAX_BACKGROUND_PROGRAMS} at once: wait for one's result, or StopCode one",
                ids.len(),
                ids.join(", ")
            ));
        }
        table.last += 1;
        let id = format!("c{}", table.last);
        Ok(self.seat(&mut table, id, record))
    }

    /// A seat for program `id`, taken on again at a resume: past the cap,
    /// which held when it started.
    pub(super) fn again(&self, id: &str, record: Recorder) -> (Seat, CancellationToken) {
        let mut table = self.table();
        self.seat(&mut table, id.to_string(), record)
    }

    /// No new program gets one of `ids` (the ones an earlier process gave).
    pub(super) fn reserve<'a>(&self, ids: impl IntoIterator<Item = &'a str>) {
        let mut table = self.table();
        for id in ids {
            if let Some(n) = id.strip_prefix('c').and_then(|n| n.parse::<usize>().ok()) {
                table.last = table.last.max(n);
            }
        }
    }

    fn seat(&self, table: &mut Table, id: String, record: Recorder) -> (Seat, CancellationToken) {
        let stop = CancellationToken::new();
        table.running.push(Program {
            id: id.clone(),
            stop: stop.clone(),
            record,
        });
        let seat = Seat {
            code: self.clone(),
            id,
        };
        (seat, stop)
    }

    /// Charge `spent`, what a program's tools spent of their own, to the
    /// ledger, when there is one and it is a real amount.
    pub(super) fn charge(&self, spent: f64) {
        if let Some(ledger) = self.0.ledger.get().filter(|_| spent != 0.0) {
            ledger.charge(&Usage {
                cost_usd: Some(spent),
                ..Usage::default()
            });
        }
    }

    /// Hand `text`, what program `seat` printed, to the host, then give its
    /// seat back: idle only once its result is delivered. In a durable run
    /// it is owed till main takes it in ([`taken_in`](Self::taken_in)).
    pub(super) fn deliver(&self, seat: Seat, text: String) {
        {
            let mut table = self.table();
            let record = (table.running.iter())
                .find(|p| p.id == seat.id)
                .map(|p| p.record.clone())
                .filter(Recorder::is_on);
            if let Some(record) = record {
                table.owed.push(Owed {
                    id: seat.id.clone(),
                    text: text.clone(),
                    record,
                });
            }
        }
        (self.0.deliver)(text);
        drop(seat);
    }
}

impl Seat {
    /// The program's id.
    pub(super) fn id(&self) -> &str {
        &self.id
    }
}

/// What a Code call that started program `id` in the background answers.
pub(super) fn started_text(id: &str) -> String {
    format!(
        "Code program {id} runs in the background: what it prints arrives as a message when it ends. StopCode stops it."
    )
}

/// The text the model gets when program `id` ended: which, what for, and
/// what it printed (`content`, the Code result).
pub(super) fn finished(id: &str, description: Option<&str>, content: &str) -> String {
    ended(id, "finished", description, content)
}

/// The text the model gets when a stop cut program `id` off and a resume
/// could not run it to its end: which, what for, and what its calls did
/// (`content`).
pub(super) fn cut_short(id: &str, description: Option<&str>, content: &str) -> String {
    ended(id, "did not finish", description, content)
}

fn ended(id: &str, how: &str, description: Option<&str>, content: &str) -> String {
    match description {
        Some(d) if !d.trim().is_empty() => {
            format!("[Code program {id} {how}: {}]\n\n{content}", d.trim())
        }
        _ => format!("[Code program {id} {how}]\n\n{content}"),
    }
}

/// StopCode: stop a Code program running in the background, by its id.
/// A host gives it to the agent whose Code tool has the same
/// [`BackgroundCode`].
#[derive(Debug, Clone)]
pub struct StopCodeTool(BackgroundCode);

impl StopCodeTool {
    /// StopCode over `background`'s programs.
    pub fn new(background: BackgroundCode) -> Self {
        Self(background)
    }
}

#[async_trait]
impl Tool for StopCodeTool {
    fn name(&self) -> &str {
        "StopCode"
    }
    fn kind(&self) -> &str {
        "repl.stop"
    }
    fn description(&self) -> String {
        "Stop a Code program running in the background (run_in_background), by its id. Its result never arrives; what its tool calls did stays done.".into()
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {"id": {"type": "string", "description": "The program's id, as its Code call said (\"c1\")"}},
            "required": ["id"]
        })
    }
    async fn execute(&self, input: JsonMap, _: &ToolContext) -> Result<ToolOutput, ToolError> {
        let id = req_str(&input, "id")?;
        if self.0.stop(id) {
            return Ok(ToolOutput::text(format!("Stopped Code program {id}.")));
        }
        let running = self.0.running();
        let now = if running.is_empty() {
            "none runs now".to_string()
        } else {
            format!("running: {}", running.join(", "))
        };
        Ok(ToolOutput::text(format!(
            "No Code program {id} runs in the background ({now})."
        )))
    }
}
