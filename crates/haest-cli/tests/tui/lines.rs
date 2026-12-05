//! Where the pane cannot or must not be drawn: haest draws lines, says why
//! where the pane was asked for, and prints what it always printed.

use super::*;

/// `said` with each turn's end time (`done 18:07`) as `done --:--`: two runs
/// either side of a minute's turn say the same thing at different times.
fn untimed(said: &str) -> String {
    let mut parts = said.split(" · done ");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |text, after| {
        format!("{text} · done --:--{}", after.get(5..).unwrap_or(after))
    })
}

#[test]
fn a_turns_end_time_is_left_out_of_what_two_runs_said() {
    let at = |time| format!("\n✻ Worked for 0.0s · done {time} · 10 in / 2 out\n");
    assert_eq!(untimed(&at("18:07")), untimed(&at("18:08")));
    assert_eq!(untimed("no turn ended"), "no turn ended");
}

/// A terminal too small for the pane (a bare pseudo-terminal says it has no
/// size) gets the line prompt, and says why.
#[test]
fn a_terminal_too_small_for_the_pane_gets_lines_and_says_why() {
    let home = Home::new("tui-small");
    let model = FakeModel::new(Vec::<Reply>::new());
    home.serve(&model);
    let (mut pty, end) = Pty::open();
    let mut child = haest_in_the_pane(&home, &[], &end);
    let said = pty.wait_for(Duration::from_secs(30), |s| s.contains("too small"));
    assert!(said, "no note:\n{:?}", pty.screen());
    assert!(
        !pty.screen().contains("\x1b[?2004h\x1b[?u"),
        "the pane started"
    );
    // The line prompt, drawn once it asked where the cursor is (a key typed
    // before then would be read as the answer).
    let prompt = |s: &str| {
        s.split_once("too small")
            .is_some_and(|(_, p)| p.contains("❯ "))
    };
    let drawn = pty.wait_for(Duration::from_secs(10), prompt);
    assert!(drawn, "no line prompt:\n{:?}", pty.screen());
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
}

/// stderr sent elsewhere (`2>log`): what haest says there must reach it,
/// not the pane's rows, so the run gets the line prompt and says why.
#[test]
fn stderr_not_at_the_terminal_gets_lines_and_says_why() {
    let home = Home::new("tui-stderr");
    let model = FakeModel::new(Vec::<Reply>::new());
    home.serve(&model);
    let (mut pty, end) = sized(80, 24);
    let on = || Stdio::from(end.try_clone().unwrap());
    let mut child = Reaped(
        home.command(&["--ui", "tui", "-m", "local:m"])
            .env(LOCAL_KEY.0, LOCAL_KEY.1)
            .stdin(on())
            .stdout(on())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    // The line prompt's `❯ `, or the pane's first question.
    let started = pty.wait_for(Duration::from_secs(30), |s| {
        s.contains("❯ ") || s.contains("\x1b[c")
    });
    assert!(started, "nothing started:\n{:?}", pty.screen());
    assert!(
        !pty.screen().contains("\x1b[?2004h\x1b[?u"),
        "the pane started:\n{:?}",
        pty.screen()
    );
    pty.type_keys("\x04");
    assert_eq!(exit_code(&mut child, &pty), Some(0), "{:?}", pty.screen());
    let mut said = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut said).unwrap();
    assert!(said.contains("stderr is not a terminal"), "{said:?}");
}

/// `-p`, `--json` and `--stdio` never draw the pane: with `ui = tui` set
/// they print what they always printed; only the `--ui tui` flag gets a
/// note why.
#[test]
fn runs_that_draw_lines_print_what_they_always_printed() {
    let run = |args: &[&str], vars: &[(&str, &str)]| {
        let home = Home::new("tui-lines");
        let model = FakeModel::new([Reply::Text("the answer".into())]);
        home.serve(&model);
        let vars = [&[LOCAL_KEY][..], vars].concat();
        home.haest(&[&["-m", "local:m"], args].concat(), &vars)
    };
    let plain = run(&["-p", "say it"], &[]);
    let set = run(&["-p", "say it"], &[("HAEST_UI", "tui")]);
    let flag = run(&["--ui", "tui", "-p", "say it"], &[]);
    assert_eq!(plain.stdout, set.stdout);
    assert_eq!(plain.stdout, flag.stdout);
    let (plain_said, set_said) = (untimed(&stderr(&plain)), untimed(&stderr(&set)));
    assert_eq!(plain_said, set_said, "a setting says nothing");
    assert!(stderr(&flag).contains("--ui tui"), "{}", stderr(&flag));

    // --json: the same frames, kind by kind (ids and times are the run's).
    let kinds = |out: &std::process::Output| -> Vec<String> {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap()["type"].to_string())
            .collect()
    };
    let plain = run(&["--json", "-p", "say it"], &[]);
    let set = run(&["--json", "-p", "say it"], &[("HAEST_UI", "tui")]);
    assert_eq!(kinds(&plain), kinds(&set));
    assert!(stderr(&set).is_empty(), "{}", stderr(&set));
}

/// `--stdio` with `ui = tui` set is driven as ever: no note among its
/// frames, and the turn's answer in them.
#[test]
fn stdio_with_ui_tui_set_is_driven_as_ever() {
    let home = Home::new("tui-stdio");
    let model = FakeModel::new([Reply::Text("over stdio".into())]);
    home.serve(&model);
    let mut parent = Parent::start_with(&home, &[], &[LOCAL_KEY, ("HAEST_UI", "tui")]);
    parent.turn("t1", "hi");
    let frames = parent.reply("t1");
    let (code, stderr) = parent.finish();
    let said: String = frames.iter().map(Value::to_string).collect();
    assert!(said.contains("over stdio"), "{said}");
    assert!(!said.contains("tui"), "{said}");
    assert_eq!(code, Some(0), "{stderr}");
    assert!(!stderr.contains("tui"), "{stderr}");
}
