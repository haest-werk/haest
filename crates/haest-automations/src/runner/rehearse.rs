//! A rule tried out before it is armed: its polls run once, the files it
//! would watch are counted, and nothing else happens.

use std::path::Path;

use super::{POLL_TIME, Program, digest::cut};
use crate::{Command, Effect, Engine, Files, Rule, Watch, What, Work};

/// The most of a poll's answer that is shown, in characters.
const SHOWN: usize = 1500;

/// Try `rule` out in `program`: what it would do now, a line each. Its polls
/// run once, and an engine of its own hears what they print; no step runs,
/// and nothing is saved or told. `dir` is where the relative paths of what
/// it watches start.
pub async fn rehearse<P: Program>(program: &P, rule: Rule, dir: &Path) -> Vec<String> {
    let (mut engine, name) = (Engine::new(), rule.name().to_string());
    let mut said = Vec::new();
    for effect in engine.add(program.now(), rule) {
        let (source, command) = match effect {
            Effect::Poll { source, command } => (source, command),
            Effect::Watch { watch, .. } => {
                if let Watch::Files(files) = watch.within(dir) {
                    said.push(match_now(files).await);
                }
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
            Ok(a) => {
                let printed = cut(&format!("{}{}", a.stdout, a.stderr), SHOWN);
                let code = a.exit_code;
                format!("`{run}` ended with exit code {code} and printed:\n{printed}")
            }
            Err(error) => format!("`{run}` did not run: {error}"),
        });
        for effect in engine.polled(program.now(), &source, answer) {
            match effect {
                Effect::Record(entry) => said.push(match entry.what {
                    What::Fired { .. } => "It would fire now.".into(),
                    what => what.to_string(),
                }),
                Effect::Start { work, .. } => {
                    let first = match work {
                        Work::Run { script, .. } => script.run,
                        Work::Uses { kind, .. } => kind,
                    };
                    said.push(format!("Its first step would be `{first}`."));
                }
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

/// Which files a rule would watch: a pattern that is wrong matches none, and
/// its rule would never fire.
async fn match_now(files: Files) -> String {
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
