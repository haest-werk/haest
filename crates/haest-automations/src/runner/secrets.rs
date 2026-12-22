//! The secrets of a `run` step: found as it starts, given in its environment
//! alone, and taken out of what it printed.

use super::{Program, why};
use crate::{Answer, Command, Script};

/// What stands for one in an output.
const HIDDEN: &str = "***";

/// A line of a secret shorter than this is not looked for: it would be found
/// everywhere.
const SHORTEST: usize = 4;

/// What the command of each of `wanted` prints, by its name.
pub(super) async fn find<P: Program>(
    program: &P,
    wanted: Vec<(String, Script)>,
) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    for (name, command) in wanted {
        let failed = |why: String| format!("no secret for `{name}`: {why}");
        let answer = program.run(Command::new(command), None).await;
        let answer = answer.map_err(|error| failed(error.to_string()))?;
        if answer.exit_code != 0 {
            return Err(failed(why(&answer)));
        }
        let secret = answer.stdout.trim_end_matches(['\n', '\r']);
        if secret.is_empty() {
            return Err(failed("its command printed nothing".into()));
        }
        found.push((name, secret.to_string()));
    }
    Ok(found)
}

/// `answer` without `secrets`, nor any line of one.
pub(super) fn hidden(mut answer: Answer, secrets: &[(String, String)]) -> Answer {
    let whole = secrets.iter().map(|(_, secret)| secret.as_str());
    let lines = whole.clone().flat_map(str::lines).map(str::trim);
    let mut all: Vec<_> = whole
        .chain(lines.filter(|line| line.len() >= SHORTEST))
        .collect();
    // One may be a part of another.
    all.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for text in [&mut answer.stdout, &mut answer.stderr] {
        for secret in all
            .iter()
            .filter(|secret| text.contains(**secret))
            .copied()
            .collect::<Vec<_>>()
        {
            *text = text.replace(secret, HIDDEN);
        }
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_part_of_a_secret_is_left() {
        let secrets = [("A", "abc"), ("B", "xabcx"), ("C", "-- KEY\nline one\n}")];
        let secrets = secrets.map(|(name, secret)| (name.to_string(), secret.to_string()));
        let said = Answer::new(0, "abc xabcx {}", "line one\n-- KEY\nline one\n} KEY");
        let said = hidden(said, &secrets);
        assert_eq!(said.stdout, "*** *** {}");
        assert_eq!(said.stderr, "***\n*** KEY");
    }
}
