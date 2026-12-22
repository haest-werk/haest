//! The wire's bytes, pinned. Every literal here is what haest-wire wrote
//! before its Rust API was reworked (the first 0.3.0 cut): other programs
//! speak this format, so a change to the types must leave each line as it
//! is, and each line must read back as the value that wrote it.

use haest_wire::{
    Access, AliasInfo, Answer, Answerer, ApprovalAsk, ApprovalAuto, AskKind, AutomationInfo,
    CommandFrom, CommandInfo, Commands, CompactTrigger, Compacted, Control, Envelope, Framer,
    Hello, Inbound, Inventory, JobEnd, JobEnded, JobInfo, Level, McpServerInfo, McpState, Origin,
    Outbound, Path, Question, Reply, Request, SkillInfo, SkillSource, Snapshot, State,
    SubagentStarted, TaskInfo, TaskState, UnknownWord, decode,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;

/// `value` writes `line`, and `line` reads back as `value`.
fn pinned<T>(value: &T, line: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    assert_eq!(serde_json::to_string(value).unwrap(), line);
    assert_eq!(&serde_json::from_str::<T>(line).unwrap(), value, "{line}");
}

#[test]
fn every_request_is_the_line_it_was() {
    let requests = [
        (
            Request::Control(Control::Interrupt),
            r#"{"v":1,"id":"r1","type":"control","verb":"interrupt"}"#,
        ),
        (
            Request::Control(Control::SetModel {
                model: "a:b".into(),
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_model","model":"a:b"}"#,
        ),
        (
            Request::Control(Control::SetEffort {
                effort: Some("high".into()),
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_effort","effort":"high"}"#,
        ),
        (
            Request::Control(Control::SetEffort { effort: None }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_effort"}"#,
        ),
        (
            Request::Control(Control::Clear),
            r#"{"v":1,"id":"r1","type":"control","verb":"clear"}"#,
        ),
        (
            Request::Control(Control::Close),
            r#"{"v":1,"id":"r1","type":"control","verb":"close"}"#,
        ),
        (
            Request::Control(Control::StopAgent {
                name: "helper".into(),
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"stop_agent","name":"helper"}"#,
        ),
        (
            Request::Control(Control::MessageAgent {
                name: "helper".into(),
                text: "hi".into(),
                from: None,
                origin: None,
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"message_agent","name":"helper","text":"hi"}"#,
        ),
        (
            Request::Control(Control::MessageAgent {
                name: "helper".into(),
                text: "hi".into(),
                from: Some("Ana".into()),
                origin: None,
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"message_agent","name":"helper","text":"hi","from":"Ana"}"#,
        ),
        (
            Request::Control(Control::MessageAgent {
                name: "helper".into(),
                text: "hi".into(),
                from: Some("peer-7".into()),
                origin: Some(Origin::Agent),
            }),
            r#"{"v":1,"id":"r1","type":"control","verb":"message_agent","name":"helper","text":"hi","from":"peer-7","origin":"agent"}"#,
        ),
        (
            Request::Control(Control::StopJob { job: "b1".into() }),
            r#"{"v":1,"id":"r1","type":"control","verb":"stop_job","job":"b1"}"#,
        ),
        (
            Request::Control(Control::SetCompactAt { percent: 70 }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_compact_at","percent":70}"#,
        ),
        (
            Request::Control(Control::SetIdleCompact { on: Some(true) }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_idle_compact","on":true}"#,
        ),
        (
            Request::Control(Control::SetIdleCompact { on: None }),
            r#"{"v":1,"id":"r1","type":"control","verb":"set_idle_compact"}"#,
        ),
        (
            Request::turn("hi"),
            r#"{"v":1,"id":"r1","type":"turn","text":"hi"}"#,
        ),
        (
            Request::Turn {
                text: "hi".into(),
                origin: Some(Origin::Agent),
            },
            r#"{"v":1,"id":"r1","type":"turn","text":"hi","origin":"agent"}"#,
        ),
        (
            Request::ApprovalAnswer {
                ask: 3,
                answer: Answer::Always,
            },
            r#"{"v":1,"id":"r1","type":"approval_answer","ask":3,"answer":"always"}"#,
        ),
        (Request::Snapshot, r#"{"v":1,"id":"r1","type":"snapshot"}"#),
        (Request::History, r#"{"v":1,"id":"r1","type":"history"}"#),
        (
            Request::Inventory,
            r#"{"v":1,"id":"r1","type":"inventory"}"#,
        ),
        (Request::Commands, r#"{"v":1,"id":"r1","type":"commands"}"#),
        (
            Request::Events {
                after: 5,
                follow: true,
            },
            r#"{"v":1,"id":"r1","type":"events","after":5,"follow":true}"#,
        ),
    ];
    for (request, line) in requests {
        let inbound = Inbound::new("r1", request);
        pinned(&inbound, line);
        assert_eq!(decode(line).unwrap(), inbound, "{line}");
    }
}

#[test]
fn every_outbound_frame_is_the_line_it_was() {
    let frames = [
        Outbound::Notice {
            level: Level::Info,
            text: "n".into(),
        },
        Outbound::Notice {
            level: Level::Warning,
            text: "w".into(),
        },
        Outbound::Notice {
            level: Level::Error,
            text: "e".into(),
        },
        ask("a", AskKind::Permission),
        Outbound::Status({
            let mut s = Snapshot::default();
            s.state = State::Running;
            s.session = "x".into();
            s.model_spec = "m".into();
            s.effort = Some("high".into());
            s.usd = Some(0.25);
            s.queued = 2;
            s.inputs = 1;
            s.held = 1;
            s.waiting = vec!["one".into(), "two".into()];
            s.messages = 2;
            s.last_seq = 3;
            s
        }),
        Outbound::Status(Snapshot::default()),
        Outbound::ApprovalAsk(ApprovalAsk::new(3, "Bash", "d", "p").with_key("k")),
        Outbound::ApprovalWithdrawn { ask: 3 },
        Outbound::SubagentStarted(SubagentStarted::new("reader", "main", "d")),
        Outbound::SubagentStopped { ok: true },
        Outbound::Hello(Hello::new("x", "m", 7, Access::Command).with_token("t")),
        Outbound::Hello(Hello::new("x", "m", 7, Access::Watch)),
        Outbound::Gap {
            after: 4,
            missed: Some(2),
        },
        Outbound::Reply(Reply::done("r1").with_result(json!({"n": 1}))),
        Outbound::Reply(Reply::refused("r2", "no").into()),
    ];
    let lines = [
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"notice","level":"info","text":"n"}"#,
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"notice","level":"warning","text":"w"}"#,
        r#"{"v":1,"sid":"s1","seq":3,"ts":1000,"path":["main"],"type":"notice","level":"error","text":"e"}"#,
        r#"{"v":1,"sid":"s1","seq":4,"ts":1000,"path":["main"],"type":"ask","text":"a"}"#,
        r#"{"v":1,"sid":"s1","seq":5,"ts":1000,"path":["main"],"type":"status","state":"running","session":"x","model":"m","effort":"high","usd":0.25,"queued":2,"inputs":1,"held":1,"waiting":["one","two"],"messages":2,"lastSeq":3}"#,
        r#"{"v":1,"sid":"s1","seq":6,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"","model":"","queued":0,"messages":0,"lastSeq":0}"#,
        r#"{"v":1,"sid":"s1","seq":7,"ts":1000,"path":["main"],"type":"approval_ask","ask":3,"toolName":"Bash","description":"d","preview":"p","key":"k"}"#,
        r#"{"v":1,"sid":"s1","seq":8,"ts":1000,"path":["main"],"type":"approval_withdrawn","ask":3}"#,
        r#"{"v":1,"sid":"s1","seq":9,"ts":1000,"path":["main"],"type":"subagent_started","name":"reader","parent":"main","description":"d"}"#,
        r#"{"v":1,"sid":"s1","seq":10,"ts":1000,"path":["main"],"type":"subagent_stopped","ok":true}"#,
        r#"{"v":1,"sid":"s1","seq":11,"ts":1000,"path":["main"],"type":"hello","session":"x","model":"m","pid":7,"access":"command","token":"t"}"#,
        r#"{"v":1,"sid":"s1","seq":12,"ts":1000,"path":["main"],"type":"hello","session":"x","model":"m","pid":7,"access":"watch"}"#,
        r#"{"v":1,"sid":"s1","seq":13,"ts":1000,"path":["main"],"type":"gap","after":4,"missed":2}"#,
        r#"{"v":1,"sid":"s1","seq":14,"ts":1000,"path":["main"],"type":"reply","id":"r1","ok":true,"result":{"n":1}}"#,
        r#"{"v":1,"sid":"s1","seq":15,"ts":1000,"path":["main"],"type":"reply","id":"r2","ok":false,"error":"no"}"#,
    ];
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    for (frame, line) in frames.into_iter().zip(lines) {
        pinned(&framer.stamp(Path::main(), frame), line);
    }
    let sub = framer.stamp(
        Path::subagent("a1"),
        Outbound::SubagentStopped { ok: false },
    );
    pinned(
        &sub,
        r#"{"v":1,"sid":"s1","seq":16,"ts":1000,"path":["main","a1"],"type":"subagent_stopped","ok":false}"#,
    );
    let gap = Outbound::Gap {
        after: 9,
        missed: None,
    };
    let conn = Envelope {
        ts: 5,
        ..Envelope::connection("s1", 9, gap)
    };
    pinned(
        &conn,
        r#"{"v":1,"sid":"s1","seq":9,"ts":5,"path":["main"],"type":"gap","after":9}"#,
    );
}

/// A status from before `waiting` (no key in its line) reads as none
/// waiting: the field is additive, old peers keep speaking.
#[test]
fn a_status_from_before_waiting_reads_as_none_waiting() {
    let mut s = Snapshot::default();
    s.state = State::Running;
    s.session = "x".into();
    s.model_spec = "m".into();
    s.queued = 1;
    pinned(
        &s,
        r#"{"state":"running","session":"x","model":"m","queued":1,"messages":0,"lastSeq":0}"#,
    );
}

/// The message number a frame gained for `rewind`: a frame that names its
/// message carries `msg`, one that names none writes no key, so every line
/// above reads as before; `rewind` is a verb with its two fields, and
/// `rewound` the frame that says it was made.
#[test]
fn a_frames_message_number_and_the_rewind_verb_are_the_lines_they_are() {
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    pinned(
        &framer.stamp(Path::main(), ask("?", AskKind::Permission)),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"ask","text":"?"}"#,
    );
    pinned(
        &framer
            .stamp(Path::main(), ask("?", AskKind::Permission))
            .with_msg(7),
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"msg":7,"type":"ask","text":"?"}"#,
    );
    let rewind = r#"{"v":1,"id":"r1","type":"control","verb":"rewind","session":"s","to":4}"#;
    let asked = decode(rewind).unwrap();
    let to_4 = Control::Rewind {
        session: "s".into(),
        to: 4,
    };
    assert_eq!(asked.request, Request::Control(to_4));
    assert_eq!(serde_json::to_string(&asked).unwrap(), rewind);
    let rewound = Outbound::Rewound {
        session: "s".into(),
        to: 4,
    };
    pinned(
        &framer.stamp(Path::main(), rewound),
        r#"{"v":1,"sid":"s1","seq":3,"ts":1000,"path":["main"],"type":"rewound","session":"s","to":4}"#,
    );
}

/// What the approval asks gained once a conversation at a terminal also
/// puts them to its peers: the call an ask holds up, the terminal question
/// that is its other side, and who answered. Each is a field or a frame of
/// its own, so a reader of the lines above reads these as before.
#[test]
fn the_approval_frames_added_since_are_the_lines_they_are() {
    let frames = [
        Outbound::ApprovalAsk(ApprovalAsk::new(3, "Bash", "d", "p").with_tool_call_id("call-1")),
        Outbound::Ask(Question::new("a", AskKind::Permission).with_approval(3)),
        Outbound::ApprovalAnswered {
            ask: 3,
            answer: Some(Answer::Deny),
            by: Answerer::Terminal,
        },
        Outbound::ApprovalAnswered {
            ask: 4,
            answer: Some(Answer::Always),
            by: Answerer::Peer,
        },
        Outbound::ApprovalAuto(
            ApprovalAuto::new("Bash", "d")
                .with_tool_call_id("call-2")
                .with_key("ls"),
        ),
    ];
    let lines = [
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"approval_ask","ask":3,"toolName":"Bash","toolCallId":"call-1","description":"d","preview":"p"}"#,
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"ask","text":"a","approval":3}"#,
        r#"{"v":1,"sid":"s1","seq":3,"ts":1000,"path":["main"],"type":"approval_answered","ask":3,"answer":"deny","by":"terminal"}"#,
        r#"{"v":1,"sid":"s1","seq":4,"ts":1000,"path":["main"],"type":"approval_answered","ask":4,"answer":"always","by":"peer"}"#,
        r#"{"v":1,"sid":"s1","seq":5,"ts":1000,"path":["main"],"type":"approval_auto","toolName":"Bash","toolCallId":"call-2","description":"d","key":"ls"}"#,
    ];
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    for (frame, line) in frames.into_iter().zip(lines) {
        pinned(&framer.stamp(Path::main(), frame), line);
    }
}

/// What a terminal's question gained so a peer draws it as the terminal
/// does: what it asks, absent for an approval's (`permission`), so the ask
/// lines above, an approval's, are the lines they were. A line with no kind,
/// which is also every question a haest of 0.11.1 or older wrote, reads as
/// an approval.
#[test]
fn an_asks_kind_is_the_line_it_is() {
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    pinned(
        &framer.stamp(Path::main(), ask("Pick one: ", AskKind::Question)),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"ask","text":"Pick one: ","kind":"question"}"#,
    );
    let question = Question::new("a", AskKind::Question).with_approval(3);
    pinned(
        &framer.stamp(Path::main(), Outbound::Ask(question)),
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"ask","text":"a","approval":3,"kind":"question"}"#,
    );
    let older = r#"{"type":"ask","text":"Which color? 1-3: "}"#;
    let read: Outbound = serde_json::from_str(older).unwrap();
    assert_eq!(read, ask("Which color? 1-3: ", AskKind::Permission));
}

/// An ask whose kind is a word a newer haest added is never lost: it reads,
/// as the approval it may be (RS-INT-11), never as the harmless question.
#[test]
fn an_ask_of_a_kind_this_haest_does_not_know_reads_as_an_approval() {
    let newer = r#"{"type":"ask","text":"a","kind":"something-new"}"#;
    let read: Outbound = serde_json::from_str(newer).unwrap();
    assert_eq!(read, ask("a", AskKind::Permission));
    // The word on its own is still refused: only a frame's reader is lenient.
    assert!("something-new".parse::<AskKind>().is_err());
}

/// A notice at a level a newer haest added is never lost: it reads as a
/// warning, the line it is still shown, never dropped as a frame this
/// haest cannot read (RS-INT-11).
#[test]
fn a_notice_at_a_level_this_haest_does_not_know_reads_as_a_warning() {
    let newer = r#"{"type":"notice","level":"critical","text":"disk full"}"#;
    let read: Outbound = serde_json::from_str(newer).unwrap();
    let warning = Outbound::Notice {
        level: Level::Warning,
        text: "disk full".into(),
    };
    assert_eq!(read, warning);
    assert!("critical".parse::<Level>().is_err());
}

/// Every word a frame carries that a newer haest may add reads as its
/// enum's safe word (RS-INT-11), as None where no word is safe (an
/// `approval_answered`'s `answer`), or as written where a reader shows the
/// word (a task's state): the frame is never lost (an
/// `approval_answered` dropped leaves a dead ask queued), and the reading
/// never claims more than the newer haest said. A peer's own
/// `approval_answer` with an answer haest does not know stays refused
/// (`an_unknown_word_names_the_words_there_are`): haest never guesses an
/// answer it acts on.
#[test]
fn a_frames_word_this_haest_does_not_know_reads_as_its_safe_word() {
    let mut paused = Snapshot::default();
    paused.state = State::Running;
    let answered = |answer, by| Outbound::ApprovalAnswered { ask: 3, answer, by };
    let frames = [
        (
            r#"{"type":"approval_answered","ask":3,"answer":"allow","by":"robot"}"#,
            answered(Some(Answer::Allow), Answerer::Peer),
        ),
        (
            r#"{"type":"approval_answered","ask":3,"answer":"allow_session","by":"terminal"}"#,
            answered(None, Answerer::Terminal),
        ),
        (
            r#"{"type":"compacted","trigger":"scheduled","kept":4,"summary":"s"}"#,
            Outbound::Compacted(Compacted::new(CompactTrigger::Auto, 4, "s")),
        ),
        (
            r#"{"type":"job_ended","job":"b1","how":"oom"}"#,
            Outbound::JobEnded(JobEnded::new("b1", JobEnd::Lost)),
        ),
        (
            r#"{"type":"hello","session":"x","model":"m","pid":7,"access":"admin"}"#,
            Outbound::Hello(Hello::new("x", "m", 7, Access::Watch)),
        ),
        (
            r#"{"type":"status","state":"paused","session":"","model":"","queued":0,"messages":0,"lastSeq":0}"#,
            Outbound::Status(paused),
        ),
        (
            r#"{"type":"tasks","tasks":[{"id":"1","subject":"ship","status":"blocked"}]}"#,
            Outbound::Tasks {
                tasks: vec![TaskInfo::new("1", "ship", TaskState::from_word("blocked"))],
            },
        ),
    ];
    let mut misread: Vec<String> = frames
        .into_iter()
        .filter_map(|(line, want)| {
            let read = serde_json::from_str::<Outbound>(line).map_err(|e| e.to_string());
            (read.as_ref() != Ok(&want)).then(|| format!("{line}\n  read {read:?}"))
        })
        .collect();
    let inventory = r#"{"version":"x","tools":[],"commands":[],"skills":[],"agents":[],"mcpServers":[{"name":"db","status":"starting"}]}"#;
    let read = serde_json::from_str::<Inventory>(inventory).map(|i| i.mcp_servers[0].status);
    if read.as_ref().ok() != Some(&McpState::Failed) {
        misread.push(format!("{inventory}\n  read {read:?}"));
    }
    let commands = r#"{"commands":[{"name":"x","from":"script"}],"skills":[{"name":"y","source":"team","description":"","userInvocable":true,"modelInvocable":true}]}"#;
    let read = serde_json::from_str::<Commands>(commands)
        .map(|c| (c.commands[0].from, c.skills[0].source));
    if read.as_ref().ok() != Some(&(CommandFrom::Mod, SkillSource::Project)) {
        misread.push(format!("{commands}\n  read {read:?}"));
    }
    let turns = [
        r#"{"v":1,"id":"r1","type":"turn","text":"hi","origin":"cron"}"#,
        r#"{"v":1,"id":"r1","type":"control","verb":"message_agent","name":"h","text":"hi","origin":"cron"}"#,
    ];
    for line in turns {
        let read = decode(line).map(|i| i.request);
        let agent = matches!(
            &read,
            Ok(Request::Turn {
                origin: Some(Origin::Agent),
                ..
            } | Request::Control(Control::MessageAgent {
                origin: Some(Origin::Agent),
                ..
            }))
        );
        if !agent {
            misread.push(format!("{line}\n  read {read:?}"));
        }
    }
    // An answer read as None is written as none, and reads back as None.
    let unknown = serde_json::to_string(&answered(None, Answerer::Peer)).unwrap();
    assert_eq!(
        unknown,
        r#"{"type":"approval_answered","ask":3,"by":"peer"}"#
    );
    let back = serde_json::from_str::<Outbound>(&unknown).unwrap();
    assert_eq!(back, answered(None, Answerer::Peer));
    // The words on their own are still refused: only a frame's reader is lenient.
    assert!("robot".parse::<Answerer>().is_err() && "admin".parse::<Access>().is_err());
    assert!("allow_session".parse::<Answer>().is_err());
    assert!(
        misread.is_empty(),
        "lost or misread:\n{}",
        misread.join("\n")
    );
}

/// The ask `text`, asking `kind`.
fn ask(text: &str, kind: AskKind) -> Outbound {
    Outbound::Ask(Question::new(text, kind))
}

/// What a status gained for a host's context meter: the context the last
/// model call filled, the window it is measured against, where the
/// conversation compacts itself and how many times it has. Absent until
/// known (the count: while 0), so the status lines above read as before.
#[test]
fn the_context_fields_added_since_are_the_line_they_are() {
    let mut status = Snapshot::default();
    status.session = "x".into();
    status.model_spec = "m".into();
    status.messages = 2;
    status.context = Some(1200);
    status.window = Some(200_000);
    status.compact_at = Some(160_000);
    status.compactions = 2;
    status.last_seq = 3;
    let status = Outbound::Status(status);
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    pinned(
        &framer.stamp(Path::main(), status),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"x","model":"m","queued":0,"messages":2,"context":1200,"window":200000,"compactAt":160000,"compactions":2,"lastSeq":3}"#,
    );
    let mut split = Snapshot::default();
    split.context = Some(1200);
    split.system_tokens = Some(300);
    split.tool_tokens = Some(500);
    split.last_seq = 4;
    let split = Outbound::Status(split);
    pinned(
        &framer.stamp(Path::main(), split),
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"","model":"","queued":0,"messages":0,"context":1200,"systemTokens":300,"toolTokens":500,"lastSeq":4}"#,
    );
    let mut planning = Snapshot::default();
    planning.plan_mode = true;
    planning.last_seq = 5;
    pinned(
        &framer.stamp(Path::main(), Outbound::Status(planning)),
        r#"{"v":1,"sid":"s1","seq":3,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"","model":"","queued":0,"messages":0,"planMode":true,"lastSeq":5}"#,
    );
}

/// A conversation whose spend holds haest's estimate of a call says so
/// beside the figure; one the providers counted reads as it always did.
#[test]
fn an_estimated_spend_is_the_line_it_is() {
    let mut spent = Snapshot::default();
    spent.usd = Some(0.25);
    spent.usd_estimated = true;
    spent.last_seq = 6;
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    pinned(
        &framer.stamp(Path::main(), Outbound::Status(spent)),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"","model":"","usd":0.25,"usdEstimated":true,"queued":0,"messages":0,"lastSeq":6}"#,
    );
}

/// The conversation's USD cap rides beside its spend as `maxUsd` (T147);
/// with no cap the key is absent, as in every frame above.
#[test]
fn a_usd_cap_is_the_line_it_is() {
    let mut capped = Snapshot::default();
    capped.usd = Some(2.4345);
    capped.max_usd = Some(20.0);
    capped.last_seq = 6;
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    pinned(
        &framer.stamp(Path::main(), Outbound::Status(capped)),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"status","state":"idle","session":"","model":"","usd":2.4345,"maxUsd":20.0,"queued":0,"messages":0,"lastSeq":6}"#,
    );
}

/// A compaction as it happens: a context size is left out when nothing
/// measured or estimated it.
#[test]
fn the_compacted_frame_is_the_line_it_is() {
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    let frame = |before, after| {
        let mut cut = Compacted::new(CompactTrigger::Manual, 4, "Earlier: x.");
        (cut.context_before, cut.context_after) = (before, after);
        Outbound::Compacted(cut)
    };
    pinned(
        &framer.stamp(Path::main(), frame(Some(90_000), Some(12_000))),
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"compacted","trigger":"manual","kept":4,"summary":"Earlier: x.","contextBefore":90000,"contextAfter":12000}"#,
    );
    pinned(
        &framer.stamp(Path::main(), frame(None, None)),
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"compacted","trigger":"manual","kept":4,"summary":"Earlier: x."}"#,
    );
}

/// Each word is the JSON string it was, and its text both ways.
fn word<T>(value: T, word: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + std::fmt::Display,
    T: std::str::FromStr<Err = UnknownWord>,
{
    pinned(&value, &format!("\"{word}\""));
    assert_eq!(value.to_string(), word);
    assert_eq!(
        format!("{value:>9}|"),
        format!("{word:>9}|"),
        "a width pads"
    );
    assert_eq!(word.parse::<T>(), Ok(value), "{word}");
}

#[test]
fn every_word_is_the_word_it_was() {
    word(Origin::Human, "human");
    word(Origin::Agent, "agent");
    word(Answer::Allow, "allow");
    word(Answer::Always, "always");
    word(Answer::Deny, "deny");
    word(State::Idle, "idle");
    word(State::Running, "running");
    word(State::Compacting, "compacting");
    word(Access::Watch, "watch");
    word(Access::Command, "command");
    word(Level::Info, "info");
    word(Level::Warning, "warning");
    word(Level::Error, "error");
    word(Answerer::Terminal, "terminal");
    word(Answerer::Peer, "peer");
    word(CompactTrigger::Manual, "manual");
    word(CompactTrigger::Auto, "auto");
    word(AskKind::Permission, "permission");
    word(AskKind::Question, "question");
    word(TaskState::Pending, "pending");
    word(TaskState::InProgress, "in_progress");
    word(TaskState::Completed, "completed");
    word(CommandFrom::Haest, "haest");
    word(CommandFrom::Mod, "mod");
    word(SkillSource::User, "user");
    word(SkillSource::Project, "project");
    word(SkillSource::Plugin, "plugin");
    word(SkillSource::Builtin, "builtin");
}

/// A word a type does not know is refused the same way as text and as JSON.
#[test]
fn an_unknown_word_names_the_words_there_are() {
    let said = r#"unknown answer "maybe" (allow, always, deny)"#;
    assert_eq!("maybe".parse::<Answer>().unwrap_err().to_string(), said);
    let json = serde_json::from_str::<Answer>(r#""maybe""#).unwrap_err();
    assert!(json.to_string().starts_with(said), "{json}");
    let line = r#"{"v":1,"id":"x","type":"approval_answer","ask":1,"answer":"maybe"}"#;
    let shape = decode(line).unwrap_err();
    assert!(
        std::error::Error::source(&shape).is_some_and(|cause| cause.to_string().starts_with(said)),
        "{shape:?}"
    );
}

/// The automations' frame: every one, what is not known left out.
#[test]
fn the_automations_frame_is_the_line_it_is() {
    let mut red = AutomationInfo::new("red-ci");
    (red.description, red.running, red.runs) = (Some("ship today".into()), 1, 3);
    let mut disk = AutomationInfo::new("disk");
    (disk.paused, disk.next) = (true, Some(5000));
    let frame = Outbound::Automations {
        all: vec![red, disk],
    };
    let line = r#"{"type":"automations","all":[{"name":"red-ci","description":"ship today","paused":false,"running":1,"runs":3},{"name":"disk","paused":true,"running":0,"runs":0,"next":5000}]}"#;
    assert_eq!(serde_json::to_string(&frame).unwrap(), line);
    assert_eq!(serde_json::from_str::<Outbound>(line).unwrap(), frame);
}

/// The background jobs' frames: the running set, a job's output, its end.
#[test]
fn the_job_frames_are_the_lines_they_are() {
    let frames = [
        Outbound::Jobs {
            running: vec![JobInfo::new("b1", "npm run dev", "dev server")],
        },
        Outbound::Jobs { running: vec![] },
        Outbound::JobOutput {
            job: "b1".into(),
            text: "ready\n".into(),
        },
        Outbound::JobEnded(JobEnded::new("b1", JobEnd::Killed).with_code(137)),
        Outbound::JobEnded(JobEnded::new("b2", JobEnd::Lost)),
    ];
    let lines = [
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"jobs","running":[{"id":"b1","command":"npm run dev","description":"dev server"}]}"#,
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"jobs","running":[]}"#,
        r#"{"v":1,"sid":"s1","seq":3,"ts":1000,"path":["main"],"type":"job_output","job":"b1","text":"ready\n"}"#,
        r#"{"v":1,"sid":"s1","seq":4,"ts":1000,"path":["main"],"type":"job_ended","job":"b1","how":"killed","code":137}"#,
        r#"{"v":1,"sid":"s1","seq":5,"ts":1000,"path":["main"],"type":"job_ended","job":"b2","how":"lost"}"#,
    ];
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    for (frame, line) in frames.into_iter().zip(lines) {
        pinned(&framer.stamp(Path::main(), frame), line);
    }
}

/// The task list's frame: every task in order, only what was said of each;
/// an empty list after a clear.
#[test]
fn the_tasks_frame_is_the_line_it_is() {
    let mut running = TaskInfo::new("2", "Run the tests", TaskState::InProgress);
    running.active_form = Some("Running the tests".into());
    running.blocked_by = vec!["1".into()];
    let frames = [
        Outbound::Tasks {
            tasks: vec![
                TaskInfo::new("1", "Read the code", TaskState::Completed),
                running,
            ],
        },
        Outbound::Tasks { tasks: vec![] },
    ];
    let lines = [
        r#"{"v":1,"sid":"s1","seq":1,"ts":1000,"path":["main"],"type":"tasks","tasks":[{"id":"1","subject":"Read the code","status":"completed"},{"id":"2","subject":"Run the tests","status":"in_progress","activeForm":"Running the tests","blockedBy":["1"]}]}"#,
        r#"{"v":1,"sid":"s1","seq":2,"ts":1000,"path":["main"],"type":"tasks","tasks":[]}"#,
    ];
    let mut framer = Framer::new("s1").with_clock(|| 1000);
    for (frame, line) in frames.into_iter().zip(lines) {
        pinned(&framer.stamp(Path::main(), frame), line);
    }
}

/// A task state a newer haest added (`cancelled`) is kept as written: a
/// tasks frame read and written again says the same word, never `pending`.
#[test]
fn a_newer_haests_task_state_is_kept_as_written() {
    let line = r#"{"type":"tasks","tasks":[{"id":"1","subject":"ship","status":"cancelled"}]}"#;
    let read: Outbound = serde_json::from_str(line).unwrap();
    assert_eq!(serde_json::to_string(&read).unwrap(), line);
}

/// Every task state, each this haest knows and one a newer haest added,
/// reads back as itself: from its word, and through a tasks frame. An
/// `Unknown` holding a known word, which would read back as that word's
/// state, cannot be made (the `compile_fail` example on `TaskState`).
#[test]
fn every_task_state_reads_back_as_itself() {
    let newer = TaskState::from_word("cancelled");
    for state in TaskState::ALL.iter().cloned().chain([newer]) {
        assert_eq!(TaskState::from_word(state.as_str()), state, "its word");
        let line = serde_json::to_string(&TaskInfo::new("1", "s", state.clone())).unwrap();
        let back: TaskInfo = serde_json::from_str(&line).unwrap();
        assert_eq!(back.status, state, "through a tasks frame");
    }
}

/// The frames that hold a struct naming its keys in camelCase (`hello`,
/// `reply`, `subagent_started`, `job_ended`) read and write the bytes they
/// always have, every field present: each key is one word, or renamed on
/// its own (`hello`'s `model`).
#[test]
fn the_frames_made_of_structs_keep_their_bytes() {
    let lines = [
        r#"{"type":"hello","session":"x","model":"m","pid":7,"access":"command","token":"t"}"#,
        r#"{"type":"reply","id":"r1","ok":true,"result":{"n":1}}"#,
        r#"{"type":"reply","id":"r2","ok":false,"error":"busy","code":"retry_later"}"#,
        r#"{"type":"subagent_started","name":"reader","parent":"main","description":"d"}"#,
        r#"{"type":"job_ended","job":"b1","how":"killed","code":137}"#,
    ];
    for line in lines {
        let read: Outbound = serde_json::from_str(line).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), line);
    }
}

/// The inventory a reply carries: camelCase keys, an MCP server's state as
/// a word, its error only when it failed, the ANVIL kinds only when some
/// are asked.
#[test]
fn the_inventory_is_the_json_it_is() {
    let mut offered = Inventory::new("0.9.0");
    offered.tools = vec!["Read".into()];
    offered.commands = vec!["model".into(), "plan".into()];
    offered.skills = vec!["review".into()];
    offered.mcp_servers = vec![
        McpServerInfo::connected("echo"),
        McpServerInfo::failed("broken", "spawn /no/such/program"),
    ];
    pinned(
        &offered,
        r#"{"version":"0.9.0","tools":["Read"],"commands":["model","plan"],"skills":["review"],"agents":[],"mcpServers":[{"name":"echo","status":"connected"},{"name":"broken","status":"failed","error":"spawn /no/such/program"}]}"#,
    );
    // The ANVIL kinds asked, last, only when there are some: the line
    // above, with none, is also what an older haest sends.
    offered.anvil = vec!["choice".into(), "input".into()];
    pinned(
        &offered,
        r#"{"version":"0.9.0","tools":["Read"],"commands":["model","plan"],"skills":["review"],"agents":[],"mcpServers":[{"name":"echo","status":"connected"},{"name":"broken","status":"failed","error":"spawn /no/such/program"}],"anvil":["choice","input"]}"#,
    );
}

/// The `commands` reply: camelCase keys, `from` and `source` as words, a
/// command's `about` and `args` only when it says them, a skill's `plugin`,
/// `argumentHint` and `allowedTools` only when it has them, its `path`
/// only when it has a file; both invocation flags always.
#[test]
fn the_commands_are_the_json_they_are() {
    let offered = Commands::new(
        [
            CommandInfo::new("model", CommandFrom::Haest)
                .with_about("Switch the model")
                .with_args("<spec|alias>"),
            CommandInfo::new("compact", CommandFrom::Haest).with_about("Summarize"),
            CommandInfo::new("wave", CommandFrom::Mod),
        ],
        [
            SkillInfo::new("p:x", SkillSource::Plugin, "does x")
                .with_plugin("p")
                .with_argument_hint("<file>")
                .with_allowed_tools(["Read"])
                .with_path("/abs/SKILL.md"),
            SkillInfo::new("tidy", SkillSource::Builtin, "")
                .with_user_invocable(false)
                .with_model_invocable(true),
        ],
    );
    pinned(
        &offered,
        r#"{"commands":[{"name":"model","about":"Switch the model","args":"<spec|alias>","from":"haest"},{"name":"compact","about":"Summarize","from":"haest"},{"name":"wave","from":"mod"}],"skills":[{"name":"p:x","source":"plugin","plugin":"p","description":"does x","userInvocable":true,"modelInvocable":true,"argumentHint":"<file>","allowedTools":["Read"],"path":"/abs/SKILL.md"},{"name":"tidy","source":"builtin","description":"","userInvocable":false,"modelInvocable":true}]}"#,
    );
    pinned(&Commands::default(), r#"{"commands":[],"skills":[]}"#);
}

/// The model aliases, last, only when there are some: each one's spec only
/// when it runs on one, `user` only for the user's own. An inventory
/// without them (an older haest's) reads as none.
#[test]
fn the_inventorys_aliases_are_the_json_they_are() {
    let mut offered = Inventory::new("0.9.0");
    offered.aliases = vec![
        AliasInfo::new("opus", Some("openrouter:anthropic/claude-opus-5.5".into())),
        AliasInfo::new("mine", Some("opencode-go:glm-5.4".into())).with_user(true),
        AliasInfo::new("fugu", None),
    ];
    pinned(
        &offered,
        r#"{"version":"0.9.0","tools":[],"commands":[],"skills":[],"agents":[],"mcpServers":[],"aliases":[{"name":"opus","spec":"openrouter:anthropic/claude-opus-5.5"},{"name":"mine","spec":"opencode-go:glm-5.4","user":true},{"name":"fugu"}]}"#,
    );
    let older =
        r#"{"version":"0.9.0","tools":[],"commands":[],"skills":[],"agents":[],"mcpServers":[]}"#;
    let read: Inventory = serde_json::from_str(older).unwrap();
    assert!(read.aliases.is_empty());
    assert_eq!(serde_json::to_string(&read).unwrap(), older);
}
