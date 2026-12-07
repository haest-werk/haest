//! ANVIL blocks in an answer, as the `haest` binary handles them: the REPL
//! asks them once the turn has ended and sends the answer back as the
//! anvil-md crate's stamp, framed as data; a run that answers once never
//! asks.
//!
//! No test sleeps for haest to be ready: a question is answered once the
//! terminal saw it drop what was typed ahead ([`Pty::wait_for_flushes`]),
//! the prompt once the line editor has the terminal ([`Pty::at_prompt`]).

mod support;

use std::{
    process::{Command, Stdio},
    time::Duration,
};

use anvil_md::{Answer, Fence, StampOptions, parse};
use haest::mods::__private::anvil::unframed;
use serde_json::{Value, json};
use support::{
    ControlDir, FakeModel, Home, LOCAL_KEY, Parent, Reply,
    background::Peer,
    osc::{reports, states},
    pty::{Pty, keys_cooked},
    reaped::Reaped,
    teaches_anvil, ty,
};

const BLOCK: &str = "@choice id=env\n? Deploy where?\n- prod | Production\n- stage | Staging";

/// What the choice asks, at the end of its line.
const ASKED: &str = "Type 1 to 2";

/// An answer that asks [`BLOCK`].
fn asking() -> Reply {
    Reply::Text(format!("Pick one.\n\n```anvil\n{BLOCK}\n```\n"))
}

/// The text of the last message of a request `body`, a user turn.
fn last_turn(body: &Value) -> String {
    let content = &body["messages"].as_array().unwrap().last().unwrap()["content"];
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        other => other.to_string(),
    }
}

/// How long a test waits for anything haest shows.
const WAIT: Duration = Duration::from_secs(30);

/// `haest` with `args` and `--anvil choice`, on the terminal `pty_end`.
fn haest_on(home: &Home, args: &[&str], pty_end: &std::os::fd::OwnedFd) -> Command {
    let tty = || Stdio::from(pty_end.try_clone().unwrap());
    let mut cmd = home.command(&[&["-m", "local:m", "--anvil", "choice"], args].concat());
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    cmd
}

/// `cmd` started: the `haest` under test, killed with the tools it runs and
/// reaped when it drops, however the test ends.
fn spawn(mut cmd: Command) -> Reaped {
    Reaped(cmd.spawn().unwrap())
}

/// The REPL asks the choice once the turn has ended; the row typed goes
/// back as the next user turn, holding exactly the crate's stamp.
#[test]
fn an_answered_choice_goes_back_as_the_crates_stamp() {
    let home = Home::new("anvil-repl");
    let model = FakeModel::new([asking(), Reply::Text("Staging it is.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let haest = spawn(haest_on(&home, &["deploy"], &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    pty.type_keys("2\n");
    let next = pty.wait_for(WAIT, |s| s.contains("Staging it is."));
    drop(haest);
    assert!(next, "{}", pty.screen());
    let sent = model.requests();
    assert_eq!(sent.len(), 2, "{}", pty.screen());
    let block = &parse(BLOCK, Fence::Complete).blocks[0];
    let pick = Answer::Pick(vec!["stage".into()]);
    let stamp = block.stamp(&pick, &StampOptions::new()).unwrap().to_xml();
    // The whole turn is the stamp, inside AnvilMod's frame (§8.1).
    let turn = last_turn(&sent[1]);
    assert_eq!(unframed(&turn), Some(stamp.as_str()), "{turn}");
}

/// While a question waits, the terminal's status says one does
/// (`blocked:question`, D82) and never what it asks; answered, the stamps'
/// turn works.
#[test]
fn a_question_tells_the_terminal_an_answer_is_waited_for() {
    let home = Home::new("anvil-status");
    let model = FakeModel::new([asking(), Reply::Text("Staging it is.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut cmd = haest_on(&home, &["deploy"], &end);
    cmd.env("TERM", "xterm-256color");
    let haest = spawn(cmd);
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    let waits = |s: &str| states(s).last().is_some_and(|l| l == "blocked:question");
    assert!(pty.wait_for(WAIT, waits), "{:?}", states(&pty.screen()));
    pty.type_keys("2\n");
    let next = pty.wait_for(WAIT, |s| s.contains("Staging it is."));
    drop(haest);
    assert!(next, "{}", pty.screen());
    let screen = pty.screen();
    let seen = states(&screen);
    let blocked = seen.iter().position(|s| s == "blocked:question").unwrap();
    // Asked between turns: idle once answered, then the stamps' turn works.
    assert_eq!(
        seen[blocked - 1..blocked + 3],
        ["done", "blocked:question", "idle", "working"]
    );
    let said = reports(&screen)[blocked].msg().unwrap_or_default();
    assert!(
        !said.contains("Deploy"),
        "the question in a report: {said:?}"
    );
}

/// Ctrl+D at the question leaves it: the prompt opens, and the line typed
/// there goes as it is, no stamp. The question is not asked again.
#[test]
fn ctrl_d_leaves_the_questions_for_a_reply_in_the_humans_words() {
    let home = Home::new("anvil-leave");
    let model = FakeModel::new([asking(), Reply::Text("Fine, neither.".into())]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let haest = spawn(haest_on(&home, &["deploy"], &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    let before = pty.screen().len();
    pty.type_keys("\x04");
    let left = pty.wait_for(WAIT, |s| s.contains("unanswered"))
        && pty.at_prompt(before, WAIT, "neither, hold off\n");
    assert!(left, "{}", pty.screen());
    let next = pty.wait_for(WAIT, |s| s.contains("Fine, neither."));
    drop(haest);
    assert!(next, "{}", pty.screen());
    let sent = model.requests();
    assert_eq!(last_turn(&sent[1]), "neither, hold off", "{}", pty.screen());
    assert_eq!(pty.screen().matches(ASKED).count(), 1, "{}", pty.screen());
}

/// SIGTERM while a secret is typed hidden ends haest by SIGTERM, the
/// terminal's echo on again, as the read's own end leaves it (D80).
#[test]
fn sigterm_at_a_hidden_answer_leaves_the_terminals_echo_on() {
    use std::os::unix::process::ExitStatusExt;

    let home = Home::new("anvil-secret-term");
    let block = "@input id=api\n? Key?\n_ token* | secret | API key";
    let asking = Reply::Text(format!("Key, please.\n\n```anvil\n{block}\n```\n"));
    let model = FakeModel::new([asking]);
    home.serve(&model);
    let (pty, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut cmd = home.command(&["-m", "local:m", "--anvil", "input", "deploy"]);
    cmd.env(LOCAL_KEY.0, LOCAL_KEY.1)
        .stdin(tty())
        .stdout(tty())
        .stderr(tty());
    let mut haest = spawn(cmd);
    let asked = pty.wait_for(WAIT, |s| s.contains("API key (")) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    assert!(!keys_cooked(&end), "echo on at a hidden answer");
    assert!(haest.signal(libc::SIGTERM), "not sent");
    assert!(haest.exits(WAIT), "{}", pty.screen());
    let status = haest.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    assert!(keys_cooked(&end), "echo still off:\n{}", pty.screen());
}

/// Keys handed over with Ctrl+D and no Enter answer nothing: the line was
/// never ended, so the question is left as an empty Ctrl+D leaves it, and
/// no stamp goes back.
#[test]
fn keys_handed_over_with_ctrl_d_answer_nothing() {
    let home = Home::new("anvil-eof-keys");
    let model = FakeModel::new([asking()]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let haest = spawn(haest_on(&home, &["deploy"], &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    let before = pty.screen().len();
    pty.type_keys("1\x04");
    let left = pty.wait_for(WAIT, |s| s[before..].contains("unanswered"))
        && pty.at_prompt(before, WAIT, "");
    drop(haest);
    assert!(left, "{}", pty.screen());
    assert_eq!(model.requests().len(), 1, "{}", pty.screen());
}

/// Input another program sends while a question waits runs at once, with
/// no key pressed: the questions are left unanswered, and its turn runs.
#[test]
fn a_peers_input_at_a_question_runs_with_no_key_pressed() {
    let home = Home::new("anvil-peer");
    let dir = ControlDir::new("anvilpeer");
    let model = FakeModel::new([asking(), Reply::Text("Heard the peer.".into())]);
    home.serve(&model);
    let (pty, end) = Pty::open();
    let flag = dir.flag();
    let socket = ["--control-socket", "command", flag.as_str(), "deploy"];
    let haest = spawn(haest_on(&home, &socket, &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    let mut send = home.command(&["ctl", "send", &dir.sid(), "from a peer", &flag]);
    send.stdout(Stdio::null()).stderr(Stdio::null());
    let mut peer = spawn(send);
    let ran = pty.wait_for(WAIT, |s| s.contains("Heard the peer."));
    let sent = peer.exits(WAIT);
    drop(haest);
    assert!(ran, "the peer's turn waited:\n{}", pty.screen());
    assert!(sent, "ctl send still waits:\n{}", pty.screen());
    let requests = model.requests();
    assert_eq!(requests.len(), 2, "{}", pty.screen());
    assert!(last_turn(&requests[1]).contains("from a peer"));
}

/// A background job that ends while a question waits is no input: the
/// question stays asked (the job's turn waits for it, PLAN D93), also once
/// a status counts the job's end (a peer sets the effort meanwhile), and
/// the row typed then goes back as the stamp.
#[test]
fn a_jobs_end_at_a_question_leaves_it_asked() {
    const UNTIL_GO: &str = "until [ -e go ]; do sleep 0.05; done";
    let home = Home::new("anvil-job");
    let dir = ControlDir::new("anviljob");
    let job = json!({"command": UNTIL_GO, "description": "wait", "run_in_background": true});
    let model = FakeModel::routed(move |body| {
        let last = body["messages"].as_array()?.last()?.clone();
        Some(match last_turn(body).as_str() {
            _ if last["role"] == "tool" => asking(),
            "deploy" => Reply::Tool("Bash".into(), job.clone()),
            turn if unframed(turn).is_some() => Reply::Text("Staging it is.".into()),
            _ => Reply::Text("Heard the job.".into()),
        })
    });
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let flag = dir.flag();
    let socket = ["--control-socket", "command", &flag];
    let args = [&socket[..], &["--tools", "bash", "-w", "real", "deploy"]].concat();
    let haest = spawn(haest_on(&home, &args, &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    std::fs::write(home.0.join("w/go"), "").unwrap();
    let mut peer = Peer::connect(&dir, &dir.sid());
    let counted = (0..600).any(|_| {
        let id = peer.send(json!({"type": "snapshot"}));
        let waits = peer.reply(&id)["result"]["queued"] == 1;
        if !waits {
            std::thread::sleep(Duration::from_millis(50));
        }
        waits
    });
    assert!(counted, "the job's end never waited:\n{}", pty.screen());
    let id = peer.send(json!({"type": "control", "verb": "set_effort", "effort": "high"}));
    peer.reply(&id);
    pty.type_keys("2\n");
    let stamped = pty.wait_for(WAIT, |s| s.contains("Staging it is."));
    drop(haest);
    assert!(stamped, "the question was left:\n{}", pty.screen());
    assert!(!pty.screen().contains("unanswered"), "{}", pty.screen());
}

/// A watcher (`haest ctl events` at a terminal) draws the REPL's question
/// as the REPL does: plain, never in the warning's color an approval takes,
/// since its frame says it warns of nothing.
#[test]
fn a_watcher_draws_the_question_plain() {
    let home = Home::new("anvil-watch");
    let dir = ControlDir::new("anvilwatch");
    let model = FakeModel::new([asking()]);
    home.serve(&model);
    let (pty, end) = Pty::open();
    let flag = dir.flag();
    let socket = ["--control-socket", "command", flag.as_str(), "deploy"];
    let haest = spawn(haest_on(&home, &socket, &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED));
    assert!(asked, "{}", pty.screen());
    let (watch, end) = Pty::open();
    let tty = || Stdio::from(end.try_clone().unwrap());
    let mut events = home.command(&["ctl", "events", &dir.sid(), flag.as_str()]);
    events.stdout(tty()).stderr(tty());
    let watcher = spawn(events);
    drop(end);
    let shown = watch.wait_for(WAIT, |s| s.contains(ASKED));
    drop((watcher, haest));
    let screen = watch.screen();
    assert!(shown, "{screen:?}");
    // Nothing styles the question: no color, no dim, no bold. It is one
    // span, so the last SGR before its end would be the one it is drawn
    // in; there is none, or it resets what came before.
    let before = &screen[..screen.rfind(ASKED).unwrap()];
    let last = sgrs(before).pop();
    let plain = last.is_none_or(|p| p.is_empty() || p == "0");
    assert!(plain, "drawn in SGR {last:?}: {screen:?}");
}

/// The parameters of each SGR sequence (`ESC [ <params> m`) in `text`, in
/// order; other CSI sequences (the cursor's, a line's erase) are not one.
fn sgrs(text: &str) -> Vec<&str> {
    text.split("\x1b[")
        .skip(1)
        .filter_map(|seq| {
            let end = seq.find(|c: char| ('@'..='~').contains(&c))?;
            seq[end..].starts_with('m').then(|| &seq[..end])
        })
        .collect()
}

/// `/clear` starts a fresh session, with nothing answered in it: a block
/// answered before the clear is asked again when a later answer asks it.
#[test]
fn a_block_answered_before_a_clear_is_asked_again() {
    let home = Home::new("anvil-clear");
    let model = FakeModel::new([asking(), Reply::Text("Staging it is.".into()), asking()]);
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let haest = spawn(haest_on(&home, &["deploy"], &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED)) && pty.wait_for_flushes(WAIT, 1);
    assert!(asked, "{}", pty.screen());
    // No prompt opened yet: the first that does follows the stamps' turn.
    let since = pty.screen().len();
    pty.type_keys("2\n");
    let cleared = pty.at_prompt(since, WAIT, "/clear\n")
        && pty.wait_for(WAIT, |s| s.contains("fresh session"));
    assert!(cleared, "{}", pty.screen());
    let since = pty.screen().rfind("fresh session").unwrap();
    assert!(pty.at_prompt(since, WAIT, "again\n"), "{}", pty.screen());
    let again = pty.wait_for(WAIT, |s| s.matches(ASKED).count() == 2);
    drop(haest);
    assert!(again, "{}", pty.screen());
    assert!(
        !pty.screen().contains("Already answered"),
        "{}",
        pty.screen()
    );
}

/// A fence that also names a kind the parser does not know is drawn as
/// written, its rows unnumbered: the question lists them, numbered, so
/// the number typed means a row the human can see.
#[test]
fn a_block_drawn_as_written_is_asked_with_its_rows_listed() {
    let home = Home::new("anvil-as-written");
    let fence = format!("{BLOCK}\n\n@wobble id=w\nwhat is this");
    let model = FakeModel::new([Reply::Text(format!("Pick.\n\n```anvil\n{fence}\n```\n"))]);
    home.serve(&model);
    let (pty, end) = Pty::open();
    let haest = spawn(haest_on(&home, &["deploy"], &end));
    drop(end);
    let asked = pty.wait_for(WAIT, |s| s.contains(ASKED));
    drop(haest);
    assert!(asked, "{}", pty.screen());
    let screen = pty.screen();
    assert!(
        screen.contains("- prod | Production"),
        "drawn as written:\n{screen}"
    );
    // A row of its own: the number, then the label, however spaced.
    let question = &screen[screen.rfind("Deploy where?").unwrap()..];
    let listed = |l: &str| l.split_whitespace().eq(["1", "Production"]);
    assert!(question.lines().any(listed), "{question}");
}

/// `-p` (and `--json -p`) draws the answer and exits: one model call, no
/// question.
#[test]
fn a_run_that_answers_once_never_asks() {
    for (name, args) in [
        ("anvil-p", &["-p", "deploy"][..]),
        ("anvil-json", &["--json", "-p", "deploy"]),
    ] {
        let home = Home::new(name);
        let model = FakeModel::new([asking()]);
        home.serve(&model);
        let (pty, end) = Pty::open();
        let mut haest = spawn(haest_on(&home, args, &end));
        drop(end);
        let exited = haest.exits(WAIT);
        drop(haest);
        assert!(exited, "{args:?} still runs:\n{}", pty.screen());
        assert!(pty.screen().contains("Production"), "{}", pty.screen());
        assert!(
            !pty.screen().contains(ASKED),
            "{args:?} asked:\n{}",
            pty.screen()
        );
        assert_eq!(model.requests().len(), 1);
    }
}

/// `--stdio`: the answer's frames reach the parent, and nothing is asked
/// here. The model is taught the blocks: the parent answers them, as the
/// setting says.
#[test]
fn over_stdio_nothing_is_asked() {
    let home = Home::new("anvil-stdio");
    let model = FakeModel::new([asking()]);
    home.serve(&model);
    let mut parent = Parent::start(&home, &["--anvil", "choice"]);
    parent.turn("t1", "deploy");
    let frames = parent.reply("t1");
    let (code, _) = parent.finish();
    assert_eq!(code, Some(0));
    assert!(frames.iter().all(|f| ty(f) != "ask"), "{frames:#?}");
    let sent = model.requests();
    assert_eq!(sent.len(), 1);
    assert!(teaches_anvil(&sent[0]));
}
