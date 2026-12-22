//! A rule tried out before it is armed (`dry_run`): its polls run once, and
//! nothing else does.

use haest_automations::{Command, Effect, Engine, Program, Rule, What, Work};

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
            let Effect::Poll {
                source, command, ..
            } = effect
            else {
                continue;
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
