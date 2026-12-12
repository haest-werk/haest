//! T154 review M1, S5: a kept member's idle tick that something else cuts
//! into. A resume while a ping or a compaction is in flight stops the tick,
//! waits for it (no deadlock), goes on from the history the tick left, and
//! no write of the tick's lands after the resume's newer generation. A tick
//! stopped by a resume that did not start leaves the member ticking. On
//! paused time.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{StreamExt, stream};
use haest_core::{
    AssistantMessage, Provider, ProviderEvent, ProviderRequest, ProviderStream, StopReason, Usage,
    cache::PrewarmRefused,
    fs::{Fs, MemFs},
    provider::ProviderRef,
    testing::{ScriptedProvider, text_answer},
};
use haest_settings::CacheSettings;
use serde_json::json;
use tokio::{sync::Notify, time::sleep};

use super::{
    super::super::{
        fake::Host,
        lifecycle::Lifecycle,
        support::{Rig, Script, agent},
    },
    MSG, NAME, answers, answers_after,
    wake::main_sends_later,
    warm::{
        DIR, HOUR, compacts, holds_the_brief, keep_warm, long_turn, pings, rig,
        starts_on_the_brief, summary,
    },
};
use crate::agents::{AgentDirectory, AgentMessage, MAIN_AGENT, Sidechains, SubagentCaps};

/// Which of the member's requests is held, and how it lets go.
#[derive(Clone, Copy)]
enum Hold {
    /// Its first pre-warm, until the request is cancelled.
    FirstPing,
    /// Its request number `n` (from 0), until [`Gated::release`], whatever
    /// its cancel says; it then answers from the script.
    Call(usize),
    /// Every pre-warm, for this long.
    PingsTake(Duration),
    /// Its request number `n` (from 0), for this long; it then answers
    /// from the script.
    CallTakes(usize, Duration),
}

/// The member's model: answers from a script, a pre-warm by reading the
/// cache, but one request ([`Hold`]) is held. [`Gated::entered`] fires when
/// the held one went out.
#[derive(Clone)]
struct Gated {
    script: ScriptedProvider,
    hold: Hold,
    entered: Arc<Notify>,
    release: Arc<Notify>,
    seen: Arc<Mutex<(usize, usize)>>,
    requests: Arc<Mutex<Vec<ProviderRequest>>>,
}

impl Gated {
    fn new(hold: Hold, script: Vec<AssistantMessage>) -> Self {
        Self {
            script: ScriptedProvider::new(script),
            hold,
            entered: Arc::default(),
            release: Arc::default(),
            seen: Arc::default(),
            requests: Arc::default(),
        }
    }

    /// The last request that was not a pre-warm.
    fn last_turn_request(&self) -> ProviderRequest {
        let requests = self.requests.lock().unwrap();
        let turn = requests.iter().rev().find(|r| !r.prewarm);
        turn.cloned().unwrap()
    }
}

/// A pre-warm's answer: nothing said, 1000 tokens read, $0.01.
fn read() -> AssistantMessage {
    let mut m = AssistantMessage::start("fake", "m");
    m.stop_reason = StopReason::MaxTokens;
    m.usage = Usage::default().with_cost_usd(0.01);
    m.usage.cache_read = 1_000;
    m
}

impl Provider for Gated {
    fn id(&self) -> &str {
        "fake"
    }
    fn check_prewarm(&self, _req: &ProviderRequest) -> Result<(), PrewarmRefused> {
        Ok(())
    }
    fn stream(&self, req: ProviderRequest) -> ProviderStream {
        self.requests.lock().unwrap().push(req.clone());
        let (pings, calls) = {
            let mut seen = self.seen.lock().unwrap();
            let slot = if req.prewarm {
                &mut seen.0
            } else {
                &mut seen.1
            };
            *slot += 1;
            *seen
        };
        let entered = self.entered.clone();
        match self.hold {
            Hold::FirstPing if req.prewarm && pings == 1 => Box::pin(stream::once(async move {
                entered.notify_one();
                req.cancel.cancelled().await;
                let mut m = AssistantMessage::start("fake", "m");
                m.stop_reason = StopReason::Aborted;
                ProviderEvent::Done(m)
            })),
            Hold::PingsTake(takes) if req.prewarm => Box::pin(stream::once(async move {
                sleep(takes).await;
                ProviderEvent::Done(read())
            })),
            _ if req.prewarm => Box::pin(stream::once(async { ProviderEvent::Done(read()) })),
            Hold::CallTakes(n, takes) if calls == n + 1 => {
                let script = self.script.clone();
                let answer = async move {
                    sleep(takes).await;
                    script.stream(req)
                };
                Box::pin(stream::once(answer).flatten())
            }
            Hold::Call(n) if calls == n + 1 => {
                let (release, script) = (self.release.clone(), self.script.clone());
                let answer = async move {
                    entered.notify_one();
                    release.notified().await;
                    script.stream(req)
                };
                Box::pin(stream::once(answer).flatten())
            }
            _ => self.script.stream(req),
        }
    }
}

/// A conversation whose member runs on `model`, kept on disk, under `cache`.
fn rig_on(model: &Gated, fs: &Arc<MemFs>, main: Script, cache: CacheSettings) -> Rig {
    let host = Host {
        sub_model: Some(ProviderRef::new(model.clone())),
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        ..Host::default()
    };
    rig(main, answers(), SubagentCaps::default(), host, cache)
}

/// The file names in the sidechain directory, sorted.
async fn names_in(fs: &Arc<MemFs>) -> Vec<String> {
    let entries = fs.read_dir(Path::new(DIR)).await.unwrap_or_default();
    let mut names: Vec<String> = entries.into_iter().map(|e| e.name).collect();
    names.sort();
    names
}

/// Main's message that wakes the member up.
fn woken() -> AgentMessage {
    AgentMessage::new(agent(MAIN_AGENT), NAME, MSG).with_wake_up(true)
}

/// A resume while the member's ping is out: the ping stops, the resume runs
/// on the history it had, and its generation on disk is the one left.
#[tokio::test(start_paused = true)]
async fn a_resume_while_a_ping_is_in_flight_stops_it_and_goes_on() {
    let model = Gated::new(
        Hold::FirstPing,
        vec![text_answer("done"), text_answer("again")],
    );
    let fs = Arc::new(MemFs::new());
    let mut r = rig_on(&model, &fs, main_sends_later(&json!({})), keep_warm(HOUR));
    r.turn("go").await;
    model.entered.notified().await;
    assert!(r.hub.deliver(woken()).is_ok());
    assert_eq!(
        answers_after(&r, 1).await.len(),
        1,
        "no deadlock: it went on"
    );
    let resumed = model.last_turn_request();
    assert_eq!(resumed.messages.len(), 3, "its turn, then the message");
    let files = names_in(&fs).await;
    assert_eq!(
        files,
        [format!("{NAME}.1.json"), format!("{NAME}.meta.json")]
    );
}

/// A resume while the member's compaction is out: the resume stops it and
/// waits for its summary call to come back (no deadlock). A summary that
/// comes back after its cancel is not applied, so the resume goes on from
/// the history the tick left as it was, and the tick writes nothing after
/// it: the resume's generation is the only one on disk.
#[tokio::test(start_paused = true)]
async fn a_resume_while_a_compaction_is_in_flight_goes_on_from_what_it_left() {
    let mut script = long_turn();
    let summary_call = script.len();
    script.extend([summary(), text_answer("again")]);
    let model = Gated::new(Hold::Call(summary_call), script);
    let fs = Arc::new(MemFs::new());
    let mut r = rig_on(&model, &fs, starts_on_the_brief(), compacts());
    r.turn("go").await;
    model.entered.notified().await;
    assert!(r.hub.deliver(woken()).is_ok());
    sleep(Duration::from_secs(1)).await;
    model.release.notify_one();
    assert_eq!(
        answers_after(&r, 1).await.len(),
        1,
        "no deadlock: it went on"
    );
    let resumed = model.last_turn_request();
    assert!(holds_the_brief(&resumed.messages), "the history as it was");
    let files = names_in(&fs).await;
    assert_eq!(
        files,
        [format!("{NAME}.1.json"), format!("{NAME}.meta.json")]
    );
    let meta = Path::new(DIR).join(format!("{NAME}.meta.json"));
    let meta = fs.read_to_string(&meta).await.unwrap();
    assert!(meta.contains("\"reopened\":1"), "{meta}");
}

/// A resume that does not start (the host refuses it) after it stopped the
/// member's ping keeps the member as it was, ticking: it is pinged again.
#[tokio::test(start_paused = true)]
async fn a_member_whose_resume_did_not_start_keeps_ticking() {
    let model = Gated::new(Hold::FirstPing, vec![text_answer("done")]);
    let fs = Arc::new(MemFs::new());
    let refuses = Arc::new(Lifecycle {
        refuse: Some(MSG),
        on_prompt: true,
        ..Lifecycle::default()
    });
    let host = Host {
        sub_model: Some(ProviderRef::new(model.clone())),
        sidechains: Some(Sidechains::new(fs.clone(), DIR)),
        lifecycle: Some(refuses),
        ..Host::default()
    };
    let main = main_sends_later(&json!({}));
    let mut r = rig(
        main,
        answers(),
        SubagentCaps::default(),
        host,
        keep_warm(HOUR),
    );
    r.turn("go").await;
    model.entered.notified().await;
    assert!(r.hub.deliver(woken()).is_ok());
    sleep(Duration::from_secs(1)).await;
    assert_eq!(pings(&r), 2, "the stopped ping, then one at once");
    sleep(Duration::from_secs(4 * 60 + 31)).await;
    assert_eq!(pings(&r), 3, "still ticking");
}

/// A member let go (/clear) while its ping is out: the ping is stopped, not
/// left running on a member nobody keeps (T154 review C5).
#[tokio::test(start_paused = true)]
async fn a_member_let_go_mid_ping_stops_the_ping() {
    let model = Gated::new(Hold::FirstPing, vec![text_answer("done")]);
    let fs = Arc::new(MemFs::new());
    let mut r = rig_on(&model, &fs, main_sends_later(&json!({})), keep_warm(HOUR));
    r.turn("go").await;
    model.entered.notified().await;
    r.hub.clear_kept();
    let requests = model.requests.lock().unwrap();
    let ping = requests.iter().find(|r| r.prewarm).unwrap();
    assert!(ping.cancel.is_cancelled(), "the ping was stopped");
}

/// A ping that takes a minute keeps the cache warm from when it was sent,
/// not from when it came back (T154 review C8): one ping at 4m30s (the
/// pings stop five minutes after the member's last call), so the member is
/// cold past 9m, not 10m.
#[tokio::test(start_paused = true)]
async fn a_ping_keeps_the_cache_warm_from_when_it_was_sent() {
    let model = Gated::new(
        Hold::PingsTake(Duration::from_secs(60)),
        vec![text_answer("done")],
    );
    let fs = Arc::new(MemFs::new());
    let five = keep_warm(Duration::from_secs(300));
    let mut r = rig_on(&model, &fs, main_sends_later(&json!({})), five);
    r.turn("go").await;
    sleep(Duration::from_secs(9 * 60 + 15)).await;
    assert_eq!(pings(&r), 1);
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_err(), "4m45s after the ping went out: {said:?}");
}

/// A compaction whose summary takes a minute, on a five-minute cache: its
/// tick starts at 4m30s, so the summary comes back after the cache expired,
/// and still lands, on disk too. Only a ping is cut when its cache expires
/// (T154 review 3 RM1).
#[tokio::test(start_paused = true)]
async fn a_slow_summary_is_not_cut_when_the_cache_expires() {
    let mut script = long_turn();
    let summary_call = script.len();
    script.extend([summary(), text_answer("again")]);
    let slow = Hold::CallTakes(summary_call, Duration::from_secs(60));
    let model = Gated::new(slow, script);
    let fs = Arc::new(MemFs::new());
    let mut r = rig_on(&model, &fs, starts_on_the_brief(), compacts());
    r.turn("go").await;
    sleep(Duration::from_secs(4 * 60 + 30 + 61)).await;
    let path = Path::new(DIR).join(format!("{NAME}.0.json"));
    let file = String::from_utf8(fs.read(&path).await.unwrap()).unwrap();
    assert!(file.contains("Earlier: it globbed"), "on disk: the summary");
}
