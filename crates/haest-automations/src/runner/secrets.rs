//! The secrets of a `run` step: found as it starts, given in its environment
//! alone, and taken out of what it printed.

use std::{mem::take, ops::Range};

use serde_json::Value;

use super::{Program, why};
use crate::{Command, Script, StepEnd};

/// What stands for one in an output.
const HIDDEN: &str = "***";

/// A line of a secret, or a number, shorter than this is not looked for: it
/// would be found everywhere.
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

/// The texts no output may show: each secret and each line of one, as it is
/// and as JSON writes it.
pub(super) struct Hidden(Vec<String>);

impl Hidden {
    pub(super) fn new(secrets: &[(String, String)]) -> Self {
        let whole = secrets.iter().map(|(_, secret)| secret.as_str());
        let lines = whole.clone().flat_map(str::lines).map(str::trim);
        let texts = whole.chain(lines.filter(|line| line.len() >= SHORTEST));
        let mut all = Vec::new();
        for text in texts {
            let json = Value::from(text).to_string();
            all.push(json[1..json.len() - 1].to_string());
            all.push(text.to_string());
        }
        all.sort_unstable();
        all.dedup();
        Self(all)
    }

    /// `end` without them. A value read from JSON has each as it is, however
    /// the command wrote it.
    pub(super) fn take_from(&self, end: &mut StepEnd) {
        end.outputs.values_mut().for_each(|value| self.value(value));
        if let Some(error) = &mut end.error {
            *error = self.text(error);
        }
    }

    fn value(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.text(text),
            Value::Number(number) => {
                let was = number.to_string();
                let now = self.text(&was);
                if was.len() >= SHORTEST && was != now {
                    *value = now.into();
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|one| self.value(one)),
            Value::Object(all) => {
                let hidden = take(all).into_iter().map(|(name, mut one)| {
                    self.value(&mut one);
                    (self.text(&name), one)
                });
                *all = hidden.collect();
            }
            Value::Null | Value::Bool(_) => {}
        }
    }

    fn text(&self, text: &str) -> String {
        // All are found first: two may share a piece.
        let mut found: Vec<Range<usize>> = Vec::new();
        for secret in &self.0 {
            let next = secret.chars().next().map_or(1, char::len_utf8);
            let mut from = 0;
            while let Some(at) = text[from..].find(secret.as_str()) {
                let at = from + at;
                found.push(at..at + secret.len());
                from = at + next;
            }
        }
        found.sort_unstable_by_key(|range| (range.start, range.end));
        let (mut out, mut end) = (String::with_capacity(text.len()), 0);
        for range in found {
            if range.start >= end {
                out.push_str(&text[end..range.start]);
                out.push_str(HIDDEN);
            }
            end = end.max(range.end);
        }
        out + &text[end..]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{Answer, runner::end_of};

    fn hidden(secrets: &[&str], answer: Answer) -> StepEnd {
        let secrets: Vec<_> = (secrets.iter())
            .map(|secret| ("A".to_string(), secret.to_string()))
            .collect();
        let mut end = end_of(Ok(answer));
        Hidden::new(&secrets).take_from(&mut end);
        end
    }

    #[test]
    fn no_part_of_a_secret_is_left() {
        let secrets = ["abc", "xabcx", "-- KEY\nline one\n}"];
        let said = Answer::new(1, "abc xabcx {}", "line one\n-- KEY\nline one\n} KEY");
        let said = hidden(&secrets, said);
        assert_eq!(said.outputs["stdout"], "*** *** {}");
        assert_eq!(said.outputs["stderr"], "***\n*** KEY");
        let why = hidden(&["hunter2"], Answer::new(1, "", "no hunter2"));
        assert_eq!(why.error.as_deref(), Some("exit code 1: no ***"));

        let shared = hidden(&["abcdef", "efghij"], Answer::new(0, "abcdefghij", ""));
        assert_eq!(shared.outputs["stdout"], "***");
        let itself = hidden(&["aaaa"], Answer::new(0, "baaaaab", ""));
        assert_eq!(itself.outputs["stdout"], "b***b");
    }

    /// Whichever way a program escapes it.
    #[test]
    fn a_secret_in_json_is_none_either() {
        let printed =
            r#"{"k": "pa\"ss/word", "l": ["pa\u0022ss\/word"], "n": 123456, "pa\"ss/word": 0}"#;
        let end = hidden(&["pa\"ss/word", "123456"], Answer::new(0, printed, ""));
        let json = json!({ "k": "***", "l": ["***"], "n": "***", "***": 0 });
        assert_eq!(end.outputs["json"], json);
        let text = end.outputs["stdout"].as_str().unwrap();
        assert_eq!(text.matches("***").count(), 3, "{text}");
        assert_eq!(end.outputs["exit_code"], 0);
    }
}
