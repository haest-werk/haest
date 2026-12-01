//! haest's side of one running engine: answer its calls, pass its beats on, and
//! stop it -- on the human's interrupt, at its deadline, or by abandoning it when
//! it does not stop within [`super::STOP_GRACE`].

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use futures::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

use super::{
    STOP_GRACE, VmSpec,
    parts::later,
    thread::Engine,
    types::{FromVm, ToVm, VmBeat, VmRun, VmStop},
};

type Answering = FuturesUnordered<BoxFuture<'static, (u64, Result<String, String>)>>;

struct Stopper {
    to_vm: mpsc::Sender<ToVm>,
    stop: Arc<AtomicBool>,
    reason: Option<VmStop>,
    kill_at: Option<Instant>,
}

impl Stopper {
    /// Cooperative first: the flag (a CPU loop sees it) and a message (a run parked on calls wakes).
    fn request(&mut self, why: VmStop) {
        if self.reason.is_some() {
            return;
        }
        self.reason = Some(why);
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.to_vm.send(ToVm::Stop);
        self.kill_at = Some(Instant::now() + STOP_GRACE);
    }

    fn finish(&self, run: VmRun) -> VmRun {
        match self.reason {
            Some(why) => VmRun {
                stopped: Some(why),
                ..run
            },
            None => run,
        }
    }
}

pub(super) async fn supervise(
    engine: Engine,
    spec: &VmSpec,
    stop: Arc<AtomicBool>,
    cancel: &CancellationToken,
    on_beat: &(dyn Fn(VmBeat) + Send + Sync),
) -> VmRun {
    let deadline = later(Instant::now(), spec.caps.timeout);
    let mut answering = Answering::new();
    let Engine { to_vm, mut from_vm } = engine;
    let mut stopper = Stopper {
        to_vm,
        stop,
        reason: None,
        kill_at: None,
    };
    let run = loop {
        tokio::select! {
            msg = from_vm.recv() => match msg {
                Some(FromVm::Done(run)) => break stopper.finish(run),
                Some(FromVm::Beat(b)) => on_beat(b),
                Some(FromVm::Call { call_id, name, args }) => match spec.native_fns.get(&name) {
                    Some(f) => answering.push(f(args).map(move |r| (call_id, r.map_err(|e| e.to_string()))).boxed()),
                    None => {
                        let text = format!("no native function {name}");
                        let _ = stopper.to_vm.send(ToVm::Answer { call_id, ok: false, text });
                    }
                },
                None => {
                    break stopper.finish(VmRun::failed("haest's JS engine ended without a result"));
                }
            },
            Some((call_id, answer)) = answering.next(), if !answering.is_empty() => {
                let (ok, text) = match answer {
                    Ok(text) => (true, text),
                    Err(text) => (false, text),
                };
                let _ = stopper.to_vm.send(ToVm::Answer { call_id, ok, text });
            }
            () = cancel.cancelled(), if stopper.reason.is_none() => stopper.request(VmStop::Interrupted),
            () = sleep_until(deadline), if stopper.reason.is_none() => stopper.request(VmStop::Timeout),
            () = sleep_until(stopper.kill_at.unwrap_or(deadline)), if stopper.kill_at.is_some() => {
                break stopper.finish(VmRun { killed: true, ..VmRun::default() });
            }
        }
    };
    wind_up(spec, &run, &mut answering).await;
    run
}

/// `run` ended with calls still answering (it was stopped, or its engine
/// failed): the spec's `on_cut` is told, and they have the time it gives to
/// end before they are dropped. Their answers reach no guest; what they
/// did on haest's side (a call's spend) is kept. The spec is asked again
/// as each one ends, and the rest are dropped once it gives no more time:
/// a call nobody waits for does not hold the result back.
async fn wind_up(spec: &VmSpec, run: &VmRun, answering: &mut Answering) {
    let Some(on_cut) = &spec.on_cut else { return };
    if answering.is_empty() {
        return;
    }
    let grace = on_cut(run.stopped);
    if grace.is_zero() {
        return;
    }
    let waited_for = async {
        while answering.next().await.is_some() {
            if on_cut(run.stopped).is_zero() {
                break;
            }
        }
    };
    let _ = timeout(grace, waited_for).await;
}
