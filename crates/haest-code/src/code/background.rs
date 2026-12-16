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
    __private::{TaskNotification, TaskStatus},
    ledger::Ledger,
    messages::Usage,
    run::{Recorder, ToolRecord},
    tool::{JsonMap, Tool, ToolContext, ToolError, ToolOutput, req_str},
};
use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::resume::{Inner, behind};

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
/// assert!(said.starts_with("<task-notification>\n<task-id>c1</task-id>"), "{said}");
/// assert!(said.contains("<status>completed</status>") && said.contains("→ 42"), "{said}");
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
    stops: Stops,
    /// Where its Code call records: off outside a durable run.
    record: Recorder,
    /// Its result was handed to the host: it has ended, and only its seat
    /// is still to be given back. A stop finds nothing to stop.
    delivered: bool,
}

/// A program's two stops.
#[derive(Clone)]
pub(super) struct Stops {
    /// Stops the program and its inner calls.
    pub(super) token: CancellationToken,
    /// Cancelled first when that stop is final (StopCode, the end of the
    /// conversation): nothing goes on with the program's calls later. A
    /// suspend leaves it alone.
    pub(super) for_good: CancellationToken,
}

impl Program {
    /// Done with for good: no resume takes it on again. Noted, landing with
    /// the run's next record (a host's flush before it exits).
    fn end(&self) {
        end(&self.id, &self.record);
    }

    /// Stop it for good.
    fn stop(&self) {
        self.stops.for_good.cancel();
        self.stops.token.cancel();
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

/// EXPERIMENTAL: what [`CodeTool::adopt`](super::CodeTool::adopt) did with
/// the programs in the background an earlier process left, by id. haest
/// may tell more in a minor release, so a host reads its fields and never
/// builds one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdoptedPrograms {
    /// Taken on: each runs again from the start, its calls matched against
    /// its records, and its result arrives when it ends.
    pub running: Vec<String>,
    /// Ended before the stop, its result not taken in: the same result is
    /// handed on again, and nothing runs.
    pub ended: Vec<String>,
    /// Cut off, and not run again (it made a call a replay cannot match):
    /// what its records say is handed on as its result.
    pub cut: Vec<String>,
}

/// A program's place in the table, given back however its task ends:
/// delivered, stopped, or a panic.
pub(super) struct Seat {
    code: BackgroundCode,
    id: String,
}

impl Drop for Seat {
    fn drop(&mut self) {
        // One seat, one entry: an id is seated at most once.
        let mut table = self.code.table();
        if let Some(at) = table.running.iter().position(|p| p.id == self.id) {
            table.running.remove(at);
        }
        drop(table);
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

    /// EXPERIMENTAL: the ids of the programs `records` (a durable
    /// conversation's tool records) say started in the background and are
    /// not done with: the ones [`CodeTool::adopt`](super::CodeTool::adopt)
    /// would take on. For a host that resumes a session and cannot take
    /// them on (no [`BackgroundCode`] now), to say so.
    pub fn left(records: &[ToolRecord]) -> Vec<String> {
        let left = behind(records).into_iter().filter(|b| !b.ended);
        left.map(|b| b.program).collect()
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
    /// that id runs (one whose result was delivered has ended).
    /// EXPERIMENTAL: in a durable run it is done with for good, and no
    /// resume takes it on again.
    pub fn stop(&self, id: &str) -> bool {
        match self.stopped_now(id) {
            Some(record) => {
                end(id, &record);
                true
            }
            None => false,
        }
    }

    /// [`stop`](Self::stop), and in a durable run its end is on record when
    /// this returns: a kill right after does not bring the program back.
    pub(super) async fn stop_recorded(&self, id: &str) -> bool {
        let Some(record) = self.stopped_now(id) else {
            return false;
        };
        let ended = Inner::BackgroundEnd {
            program: id.to_string(),
        };
        // One that did not land is still noted, and lands with the next.
        let _ = record.record(&ended).await;
        true
    }

    /// Stop program `id` for good, when it runs: where its call records.
    fn stopped_now(&self, id: &str) -> Option<Recorder> {
        let table = self.table();
        let p = (table.running.iter()).find(|p| p.id == id && !p.delivered)?;
        p.stop();
        Some(p.record.clone())
    }

    /// Stop every program running ([`stop`](Self::stop)); how many there
    /// were. EXPERIMENTAL: in a durable run each is done with for good, and
    /// so is every result delivered and not taken in yet: no resume takes
    /// one on again.
    pub fn stop_all(&self) -> usize {
        let mut table = self.table();
        for p in table.running.iter().filter(|p| !p.delivered) {
            p.end();
            p.stop();
        }
        for owed in std::mem::take(&mut table.owed) {
            end(&owed.id, &owed.record);
        }
        table.running.iter().filter(|p| !p.delivered).count()
    }

    /// EXPERIMENTAL: suspend every program running, to be taken on when the
    /// durable run is resumed ([`CodeTool::adopt`](super::CodeTool::adopt)):
    /// stopped as [`stop`](Self::stop) stops it, but not done with, and a
    /// result delivered and not taken in stays owed, so the resume hands it
    /// on again. One outside a durable run is stopped for good. Returns how
    /// many ran.
    pub fn suspend_all(&self) -> usize {
        let table = self.table();
        let running = table.running.iter().filter(|p| !p.delivered);
        running
            .map(|p| {
                if !p.record.is_on() {
                    p.stops.for_good.cancel();
                }
                p.stops.token.cancel();
            })
            .count()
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
    /// and its stops. Err when [`MAX_BACKGROUND_PROGRAMS`] run already.
    pub(super) fn start(&self, record: Recorder) -> Result<(Seat, Stops), String> {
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
    /// which held when it started. None when `id` is seated already, or its
    /// result is owed (taken on twice): one id, one program, one result.
    pub(super) fn again(&self, id: &str, record: Recorder) -> Option<(Seat, Stops)> {
        let mut table = self.table();
        if table.running.iter().any(|p| p.id == id) || table.owed.iter().any(|o| o.id == id) {
            return None;
        }
        Some(self.seat(&mut table, id.to_string(), record))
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

    fn seat(&self, table: &mut Table, id: String, record: Recorder) -> (Seat, Stops) {
        let stops = Stops {
            token: CancellationToken::new(),
            for_good: CancellationToken::new(),
        };
        table.running.push(Program {
            id: id.clone(),
            stops: stops.clone(),
            record,
            delivered: false,
        });
        let seat = Seat {
            code: self.clone(),
            id,
        };
        (seat, stops)
    }

    /// Charge `spent`, what a program's tools spent of their own, to the
    /// ledger, when there is one and it is a real amount.
    pub(super) fn charge(&self, spent: f64) {
        if let Some(ledger) = self.0.ledger.get().filter(|_| spent != 0.0) {
            ledger.charge(&Usage::default().with_cost_usd(spent));
        }
    }

    /// Hand `text`, what program `seat` printed, to the host, then give its
    /// seat back: idle only once its result is delivered. A program stopped
    /// meanwhile is not delivered: whether it was is read under the table's
    /// lock, so a stop that said it stopped the program holds.
    ///
    /// EXPERIMENTAL: in a durable run its end is on record first, with the
    /// text (`background_done`, write-ahead), so a resume hands the same
    /// text on again and runs nothing; it is owed till main takes it in
    /// ([`taken_in`](Self::taken_in)).
    pub(super) async fn deliver(&self, seat: Seat, text: String) {
        let Some(record) = self.record_of(&seat) else {
            return;
        };
        if record.is_on() {
            let done = Inner::BackgroundDone {
                program: seat.id.clone(),
                text: text.clone(),
            };
            // One that did not land is still delivered: a resume then runs
            // the program again, as it did before its end was recorded.
            let _ = record.record(&done).await;
        }
        self.hand_on(seat, text);
    }

    /// [`deliver`](Self::deliver) without waiting for the record to land
    /// (it lands with the run's next): for a result a resume works out
    /// from the records again if a kill loses it.
    pub(super) fn deliver_noted(&self, seat: Seat, text: String) {
        if let Some(record) = self.record_of(&seat) {
            let _ = record.note(&Inner::BackgroundDone {
                program: seat.id.clone(),
                text: text.clone(),
            });
        }
        self.hand_on(seat, text);
    }

    /// Where the call of the program in `seat` records; None once it was
    /// stopped.
    fn record_of(&self, seat: &Seat) -> Option<Recorder> {
        let table = self.table();
        let p = table.running.iter().find(|p| p.id == seat.id)?;
        (!p.stops.token.is_cancelled()).then(|| p.record.clone())
    }

    /// Hand `text` to the host as the result of the program in `seat`,
    /// unless it was stopped, then give its seat back. Its end is not
    /// recorded here: [`deliver`](Self::deliver) does, and a resume hands
    /// on a text that is on record already.
    pub(super) fn hand_on(&self, seat: Seat, text: String) {
        let heard = {
            let mut table = self.table();
            let record = (table.running.iter_mut())
                .find(|p| p.id == seat.id && !p.stops.token.is_cancelled())
                .map(|p| {
                    p.delivered = true;
                    p.record.clone()
                });
            if let Some(record) = record.clone().filter(Recorder::is_on) {
                table.owed.push(Owed {
                    id: seat.id.clone(),
                    text: text.clone(),
                    record,
                });
            }
            record.is_some()
        };
        // The host is called with the table unlocked; the seat goes back
        // after, so the table is idle only once the result is delivered.
        if heard {
            (self.0.deliver)(text);
        }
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
    ended(id, TaskStatus::Completed, description, content)
}

/// The text the model gets when program `id` was stopped before its end
/// (its deadline; or a stop cut it off and a resume could not run it to
/// its end): which, what for, and what it printed or its calls did
/// (`content`).
pub(super) fn cut_short(id: &str, description: Option<&str>, content: &str) -> String {
    ended(id, TaskStatus::Killed, description, content)
}

/// The text the model gets when program `id` threw: which, what for, and
/// what it printed (`content`, the Code result).
pub(super) fn failed(id: &str, description: Option<&str>, content: &str) -> String {
    ended(id, TaskStatus::Failed, description, content)
}

/// Claude Code's `<task-notification>` block for program `id` (T172): the
/// program is the task, `status` says how it ended, `content` is the
/// result.
fn ended(id: &str, status: TaskStatus, description: Option<&str>, content: &str) -> String {
    let how = match status {
        TaskStatus::Completed => "finished",
        TaskStatus::Killed => "did not finish",
        TaskStatus::Failed => "failed",
    };
    let summary = match description.map(str::trim) {
        Some(d) if !d.is_empty() => format!("Code program {id} {how}: {d}"),
        _ => format!("Code program {id} {how}"),
    };
    TaskNotification::new(id, summary)
        .with_status(status)
        .with_result(content)
        .render()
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
        if self.0.stop_recorded(id).await {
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
