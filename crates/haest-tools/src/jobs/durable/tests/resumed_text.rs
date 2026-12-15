//! T169 review V1: a Bash call that started a durable run's job, resumed,
//! answers with the start message its job's kind gets from the host, read
//! off its records: a yielded call's `starting` record carries its timeout
//! (its end is awaited everywhere), one started with `run_in_background`
//! has none (a host that settles once nothing is due kills it at the
//! run's end).

use std::time::Duration;

use haest_core::{
    ToolCall,
    tool::{JsonMap, ResumeCall, Tool},
};

use super::{LEASE, Rig};
use crate::{BashOptions, BashTool, NewJob};

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_calls_start_message_follows_its_record_and_the_host() {
    for timeout in [None, Some(Duration::from_secs(60))] {
        let rig = Rig::new(LEASE);
        let mut job = NewJob::new("sleep 30");
        if let Some(t) = timeout {
            job = job.with_timeout(t);
        }
        rig.hub.launch(job, &rig.call("call-1")).await.unwrap();
        // The pair a resume reads: the start, with the timeout or without,
        // then the process it runs as.
        let (start, _process) = rig.first_job();
        assert_eq!(start.timeout_ms.is_some(), timeout.is_some());
        let records = rig.records();
        let bash = BashTool::new(BashOptions::default().with_jobs(rig.hub.clone()));
        let call = ToolCall {
            id: "call-1".into(),
            name: "Bash".into(),
            input: JsonMap::new(),
        };
        for settles in [false, true] {
            rig.hub.set_settles_when_idle(settles);
            let answer = bash.on_resume_call(&call, &records).unwrap();
            let ResumeCall::Answer(out) = answer else {
                panic!("timeout {timeout:?}, settles {settles}: {answer:?}");
            };
            let text = out.content;
            assert!(text.starts_with("Started background job b1."), "{text}");
            // Only a plain background job is stopped by the run's end.
            let ends_with_the_run = timeout.is_none() && settles;
            let why = format!("timeout {timeout:?}, settles {settles}: {text}");
            assert_eq!(
                text.contains("told when it exits"),
                !ends_with_the_run,
                "{why}"
            );
            assert_eq!(
                text.contains("ends with your final answer"),
                ends_with_the_run,
                "{why}"
            );
            assert_eq!(text.contains("foreground"), ends_with_the_run, "{why}");
        }
        rig.hub.kill_all();
    }
}
