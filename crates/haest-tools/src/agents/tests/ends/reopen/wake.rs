//! T148: main's message to a subagent that ended and idled past
//! `subagent_wake_minutes` (4m30s) is refused unless it says `wake_up`, as
//! the model provider's prompt cache has expired and a resume reads the
//! whole history again at full price. On paused time, with the default
//! caps' threshold unless a test sets its own.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use haest_core::{
    ModelFacts,
    caps::{SubagentCaps, WakeAfter},
    catalog::ModelPricing,
    provider::{ProviderRef, ProviderRequest},
};
use haest_providers::{
    CompatOptions, CompatProvider,
    testing::{FakeHttp, FakeReply, chat_sse},
};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use super::{
    super::super::{
        fake::Host,
        support::{Rig, Script, agent, call, now, say},
    },
    MSG, NAME, answers, answers_after, with,
};
use crate::agents::{AgentDirectory, AgentError, AgentMessage, MAIN_AGENT, Sender};

/// Main starts the member in the foreground and ends its turn; in its next
/// turn it sends the member MSG with `extra` beside it.
pub(super) fn main_sends_later(extra: &Value) -> Script {
    let brief = json!({"description": NAME, "name": NAME, "prompt": "p"});
    let spawn = call("m", "Agent", brief);
    let send = call(
        "s",
        "SendMessage",
        with(json!({"to": NAME, "message": MSG}), extra),
    );
    now(move |_, n| match n {
        0 => vec![spawn.clone()],
        2 => vec![send.clone()],
        _ => say("ok"),
    })
}

/// The caps with `wake_after` as the setting gives it, resumes on.
pub(super) fn wake_after(wake_after: Duration) -> SubagentCaps {
    let wake_after = if wake_after.is_zero() {
        WakeAfter::Never
    } else {
        WakeAfter::After(wake_after)
    };
    SubagentCaps {
        wake_after,
        ..SubagentCaps::default()
    }
}

const HOT: Duration = Duration::from_secs(4 * 60);
const COLD: Duration = Duration::from_secs(5 * 60);

/// The member ends, `idle` passes, then main sends it MSG with `extra`:
/// the rig, and what main's SendMessage came back with (its text, whether it
/// was refused). Whether it ran again is `answers_after`'s to say.
async fn sent_after(
    idle: Duration,
    extra: &Value,
    caps: SubagentCaps,
    host: Host,
) -> (Rig, (String, bool)) {
    let mut r = Rig::with_host(main_sends_later(extra), answers(), caps, host);
    r.turn("go").await;
    sleep(idle).await;
    r.turn("again").await;
    let sent = r.tool_results().remove(1);
    (r, sent)
}

/// A host that prices every model as its row says.
pub(super) struct Priced(pub(super) ModelPricing);

impl ModelFacts for Priced {
    fn pricing(&self, _spec: &str) -> Option<ModelPricing> {
        Some(self.0.clone())
    }
}

/// Whether the member went on: its new answer reached main.
async fn resumed(r: &Rig) -> bool {
    answers_after(r, 0).await.len() == 1
}

/// Hot (idle under 4m30s): the cache is warm, so a resume needs no flag.
#[tokio::test(start_paused = true)]
async fn a_member_idle_under_the_threshold_is_resumed_without_the_flag() {
    let (r, (said, refused)) =
        sent_after(HOT, &json!({}), SubagentCaps::default(), Host::default()).await;
    assert!(!refused, "{said}");
    assert!(resumed(&r).await, "it went on");
}

/// Cold (idle past 4m30s): a resume with no flag is refused, nothing runs,
/// and the member stays kept, so the same message with the flag resumes it.
#[tokio::test(start_paused = true)]
async fn a_member_idle_past_the_threshold_is_refused_without_the_flag_and_stays_kept() {
    let (r, (said, refused)) =
        sent_after(COLD, &json!({}), SubagentCaps::default(), Host::default()).await;
    assert!(refused, "{said}");
    assert!(!resumed(&r).await, "it did not run");
    let woken = AgentMessage::new(agent(MAIN_AGENT), NAME, MSG).with_wake_up(true);
    assert!(
        r.hub.deliver(woken).is_ok(),
        "still kept, its resume unused"
    );
    assert!(resumed(&r).await, "it went on");
}

/// The refusal is typed: who, and for how long it idled.
#[tokio::test(start_paused = true)]
async fn the_refusal_names_the_member_and_how_long_it_idled() {
    let (r, _) = sent_after(
        COLD,
        &json!({"wake_up": true}),
        SubagentCaps::default(),
        Host::default(),
    )
    .await;
    assert!(resumed(&r).await);
    sleep(COLD).await;
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(&refused, Err(AgentError::NeedsWakeUp { name, idle: Some(idle), .. })
            if name == NAME && *idle >= COLD),
        "{refused:?}"
    );
}

/// Cold with `wake_up: true`: it resumes exactly as a hot one does.
#[tokio::test(start_paused = true)]
async fn a_member_idle_past_the_threshold_is_resumed_with_the_flag() {
    let (r, (said, refused)) = sent_after(
        COLD,
        &json!({"wake_up": true}),
        SubagentCaps::default(),
        Host::default(),
    )
    .await;
    assert!(!refused, "{said}");
    assert!(resumed(&r).await, "it went on");
}

/// The threshold is the setting's: 10 minutes keeps a member that idled 5
/// hot, and 1 minute makes one that idled 2 cold.
#[tokio::test(start_paused = true)]
async fn the_setting_moves_the_threshold() {
    let longer = wake_after(Duration::from_secs(10 * 60));
    let (r, (said, refused)) = sent_after(COLD, &json!({}), longer, Host::default()).await;
    assert!(!refused, "5 minutes is under 10: {said}");
    assert!(resumed(&r).await);
    let shorter = wake_after(Duration::from_secs(60));
    let (r, (said, refused)) = sent_after(
        Duration::from_secs(120),
        &json!({}),
        shorter,
        Host::default(),
    )
    .await;
    assert!(refused, "2 minutes is over 1: {said}");
    assert!(!resumed(&r).await);
}

/// 0 turns the check off: any idle time resumes with no flag.
#[tokio::test(start_paused = true)]
async fn zero_turns_the_check_off() {
    let off = wake_after(Duration::ZERO);
    let day = Duration::from_secs(24 * 3600);
    let (r, (said, refused)) = sent_after(day, &json!({}), off, Host::default()).await;
    assert!(!refused, "{said}");
    assert!(resumed(&r).await);
}

/// A model whose price says a cache read costs no less than uncached input
/// has no cache to lose: no flag is needed at any idle time. One whose
/// price has a cache discount is asked, as the default is.
#[tokio::test(start_paused = true)]
async fn a_model_with_no_cache_discount_needs_no_flag_and_one_with_it_does() {
    let day = Duration::from_secs(24 * 3600);
    for (price, flag) in [
        (ModelPricing::new(3.0, 3.0, 15.0), false),
        (ModelPricing::new(0.0, 0.0, 0.0), false),
        (ModelPricing::new(3.0, 0.3, 15.0), true),
    ] {
        let mut r = Rig::new(
            main_sends_later(&json!({})),
            answers(),
            SubagentCaps::default(),
        );
        r.adjust(move |deps| deps.with_facts(Priced(price.clone())));
        r.turn("go").await;
        sleep(day).await;
        r.turn("again").await;
        let (said, refused) = r.tool_results().remove(1);
        assert_eq!(refused, flag, "{said}");
    }
}

/// A model with no price is taken as cached: it is asked.
#[tokio::test(start_paused = true)]
async fn a_model_with_no_price_is_taken_as_cached() {
    let (_, (said, refused)) =
        sent_after(COLD, &json!({}), SubagentCaps::default(), Host::default()).await;
    assert!(refused, "{said}");
}

/// The person's own message is their say: it is never refused for a cold
/// cache.
#[tokio::test(start_paused = true)]
async fn the_persons_message_resumes_a_cold_member_without_the_flag() {
    let mut r = Rig::new(super::reopens_once(), answers(), SubagentCaps::default());
    r.turn("go").await;
    assert_eq!(answers_after(&r, 0).await.len(), 1, "main's own resume");
    sleep(COLD).await;
    let said = r.deliver(Sender::Person("Operator".into()), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
    assert_eq!(answers_after(&r, 0).await.len(), 2, "it went on");
}

/// The refusal says about how many tokens a resume reads again: the context
/// the member's last model call left (1234 in, 5 out).
#[tokio::test(start_paused = true)]
async fn the_refusal_carries_how_many_tokens_the_history_holds() {
    let chunk = json!({"choices": [{"index": 0, "delta": {"content": "done"}}]});
    let stop = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]});
    let usage = json!({"choices": [], "usage": {"prompt_tokens": 1234, "completion_tokens": 5, "total_tokens": 1239}});
    let http = FakeHttp::new([FakeReply::sse(chat_sse(&[chunk, stop, usage]))]);
    let model = CompatProvider::new(CompatOptions::new("local", "k"), http);
    let host = Host {
        sub_model: Some(ProviderRef::new(model)),
        ..Host::default()
    };
    let mut r = Rig::with_host(
        main_sends_later(&json!({})),
        now(|_: &ProviderRequest, _| say("unused")),
        SubagentCaps::default(),
        host,
    );
    r.turn("go").await;
    sleep(COLD).await;
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(
            &refused,
            Err(AgentError::NeedsWakeUp {
                tokens: Some(1239),
                ..
            })
        ),
        "{refused:?}"
    );
}

/// The comparison at the threshold: idle for exactly `subagent_wake_minutes`
/// is still hot, a millisecond more is cold ("more than 4m30s").
#[tokio::test(start_paused = true)]
async fn exactly_the_threshold_is_hot_and_a_millisecond_past_it_is_cold() {
    let after = Duration::from_secs(270);
    for (idle, cold) in [(after, false), (after + Duration::from_millis(1), true)] {
        let mut r = Rig::new(
            main_sends_later(&json!({})),
            answers(),
            SubagentCaps::default(),
        );
        r.turn("go").await;
        // The member's turn ended just now; idle counts from there.
        sleep(idle).await;
        let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
        let refused = matches!(said, Err(AgentError::NeedsWakeUp { .. }));
        assert_eq!(refused, cold, "idle {idle:?}: {said:?}");
    }
}

/// A refusal uses up no resume: with one resume allowed, the refused
/// message and then the woken one still resume the member, and only after
/// that are its resumes used up.
#[tokio::test(start_paused = true)]
async fn a_refusal_uses_up_no_resume() {
    let caps = SubagentCaps {
        resumes: 1,
        ..SubagentCaps::default()
    };
    let mut r = Rig::new(main_sends_later(&json!({})), answers(), caps);
    r.turn("go").await;
    sleep(COLD).await;
    let refused = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(refused, Err(AgentError::NeedsWakeUp { .. })),
        "{refused:?}"
    );
    let woken = AgentMessage::new(agent(MAIN_AGENT), NAME, MSG).with_wake_up(true);
    assert!(
        r.hub.deliver(woken.clone()).is_ok(),
        "its one resume is still there"
    );
    assert_eq!(answers_after(&r, 0).await.len(), 1);
    let again = r.hub.deliver(woken);
    assert!(
        matches!(again, Err(AgentError::ResumesUsedUp { .. })),
        "{again:?}"
    );
}

/// A host's wall clock: tokio's paused time since `start`, plus `slept`
/// milliseconds the machine slept, which stop `Instant` (macOS, Linux) but
/// not the wall clock (RS-INT-14).
pub(super) fn wall_clock(
    start: Instant,
    slept: &Arc<AtomicU64>,
) -> impl Fn() -> u64 + Send + Sync + 'static {
    let slept = slept.clone();
    move || {
        let since = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        1_000_000_000 + since + slept.load(Ordering::SeqCst)
    }
}

/// The machine sleeps for an hour: `Instant` stops, the wall clock does not.
/// The member's idle time is the longer of the two, so it is cold.
#[tokio::test(start_paused = true)]
async fn a_sleep_that_stops_the_monotonic_clock_still_counts_as_idle() {
    let slept = Arc::new(AtomicU64::new(0));
    let mut r = Rig::new(
        main_sends_later(&json!({})),
        answers(),
        SubagentCaps::default(),
    );
    let (start, handle) = (Instant::now(), slept.clone());
    r.adjust(move |deps| deps.with_clock(wall_clock(start, &handle)));
    r.turn("go").await;
    slept.store(3_600_000, Ordering::SeqCst);
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(
        matches!(&said, Err(AgentError::NeedsWakeUp { idle: Some(idle), .. })
            if *idle >= Duration::from_secs(3600)),
        "{said:?}"
    );
}

/// A wall clock set back (a time sync) never makes a member older than
/// the monotonic clock says: it is still hot.
#[tokio::test(start_paused = true)]
async fn a_wall_clock_set_back_does_not_make_a_hot_member_cold() {
    let slept = Arc::new(AtomicU64::new(3_600_000));
    let mut r = Rig::new(
        main_sends_later(&json!({})),
        answers(),
        SubagentCaps::default(),
    );
    let (start, handle) = (Instant::now(), slept.clone());
    r.adjust(move |deps| deps.with_clock(wall_clock(start, &handle)));
    r.turn("go").await;
    slept.store(0, Ordering::SeqCst);
    let said = r.deliver(agent(MAIN_AGENT), NAME, MSG);
    assert!(said.is_ok(), "{said:?}");
}
