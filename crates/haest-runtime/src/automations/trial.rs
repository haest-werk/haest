//! A rule tried out before it is armed (`dry_run`): its polls run once, the
//! files it would watch are counted, and nothing else happens.

use haest_automations::{Command, Effect, Engine, Program, Rule, Watch, What, Work};

use super::{Automations, text};

/// How long the poll of a rule tried out may take.
const POLL_TIME: std::time::Duration = std::time::Duration::from_secs(60);

/// The most of a poll's answer that is shown.
const SHOWN: usize = 1500;

impl Automations {
    /// What `rule` would do now, a line each. An engine of its own hears
    /// what its polls print, and says which steps it would begin.
    pub(super) async fn try_out(&self, rule: Rule) -> Vec<String> {
        let program = self.runner.program();
        let (mut engine, name) = (Engine::new(), rule.name().to_string());
        let mut said = Vec::new();
        for effect in engine.add(program.now(), rule) {
            let (source, command) = match effect {
                Effect::Poll {
                    source, command, ..
                } => (source, command),
                Effect::Watch {
                    watch: Watch::Files(files),
                    ..
                } => {
                    said.push(match_now(program.here(Watch::Files(files))).await);
                    continue;
                }
                _ => continue,
            };
            let run = command.run.clone();
            let answer = program.run(Command::new(command), None);
            let answer = match tokio::time::timeout(POLL_TIME, answer).await {
                Ok(answer) => answer.map_err(|e| e.to_string()),
                Err(_) => Err(format!("it took longer than {} s", POLL_TIME.as_secs())),
            };
            said.push(match &answer {
                Ok(a) => format!(
                    "`{run}` ended with exit code {} and printed:\n{}",
                    a.exit_code,
                    text::cut(&format!("{}{}", a.stdout, a.stderr), SHOWN)
                ),
                Err(error) => format!("`{run}` did not run: {error}"),
            });
            for effect in engine.polled(program.now(), &source, answer) {
                match effect {
                    Effect::Record(entry) => said.push(match entry.what {
                        What::Fired { .. } => "It would fire now.".into(),
                        what => text::what(&what),
                    }),
                    Effect::Start { work, .. } => said.push(format!(
                        "Its first step would be `{}`.",
                        match work {
                            Work::Run { script, .. } => script.run,
                            Work::Uses { kind, .. } => kind,
                            _ => "another".into(),
                        }
                    )),
                    _ => {}
                }
            }
        }
        if said.is_empty() {
            said.push(format!(
                "`{name}` reads right. It has no poll to try: it waits for its trigger."
            ));
        }
        said
    }
}

/// Which files a rule would watch: a pattern that is wrong matches none, and
/// its rule would never fire.
async fn match_now(watch: Watch) -> String {
    let Watch::Files(files) = watch else {
        return String::new();
    };
    let all = match tokio::task::spawn_blocking(move || files.matching()).await {
        Ok(Ok(all)) => all,
        Ok(Err(error)) => return format!("It cannot watch: {error}"),
        Err(error) => return format!("It cannot watch: {error}"),
    };
    let first: Vec<_> = all.iter().take(5).map(String::as_str).collect();
    match all.len() {
        0 => "No file matches now: it would fire for the first that does.".into(),
        many => format!("{many} file(s) match now: {}", first.join(", ")),
    }
}
