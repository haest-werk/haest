//! A pick from a @choice's or a @gallery's rows ([`Question::pick`]), and a
//! destructive one asked a second time ([`Question::confirm`]).

use anvil_md::{Answer, Attr, StampOptions};
use haest::core::error::report;

use super::{Question, Step, Taken};
use crate::anvil::words::picks;

impl Question<'_> {
    pub(super) fn pick(&self) -> String {
        let rows = &self.block.options;
        let mut ask = self.lead();
        if !self.drawn {
            for (i, row) in rows.iter().enumerate() {
                let hint = row.hint.as_deref().map(|h| format!(" -- {h}"));
                let hint = hint.unwrap_or_default();
                ask.push_str(&format!("  {}  {}{hint}\n", i + 1, row.label));
            }
        }
        ask.push_str(&format!("Type 1 to {}", rows.len()));
        if self.block.is_multi() {
            ask.push_str(&format!(", commas between ({})", picks(self.block)));
        }
        let kept = self.block.defaulted();
        let kept: Vec<String> = (rows.iter().enumerate())
            .filter(|(_, r)| kept.contains(&r.value.as_str()))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !kept.is_empty() {
            ask.push_str(&format!(", Enter keeps {}", kept.join(", ")));
        }
        ask + ": "
    }

    pub(super) fn take_pick(&mut self, line: &str) -> Taken {
        let rows = &self.block.options;
        let numbered = |word: &str| {
            let n = word.parse::<usize>().ok()?;
            rows.get(n.checked_sub(1)?).map(|r| r.value.clone())
        };
        let values: Vec<String> = if line.is_empty() {
            // Enter keeps what `default=` checked; with nothing checked, a
            // one-row pick has no answer yet.
            let kept = self.block.defaulted();
            if kept.is_empty() && !self.block.is_multi() {
                return Taken::Refused(format!("Type a number from 1 to {}.", rows.len()));
            }
            kept.into_iter().map(str::to_owned).collect()
        } else {
            let words = line.split([',', ' ']).filter(|w| !w.is_empty());
            match words.map(|w| numbered(w).ok_or(w)).collect() {
                Ok(values) => values,
                Err(word) => {
                    let rows = rows.len();
                    let why = format!("\"{word}\" is not a row: type a number from 1 to {rows}.");
                    return Taken::Refused(why);
                }
            }
        };
        // Only an answer the block takes is confirmed: the refusal comes first.
        let answer = Answer::Pick(values.clone());
        if let Err(refusal) = self.block.stamp(&answer, &StampOptions::new()) {
            return Taken::Refused(report(&refusal));
        }
        let destructive = self.block.attrs.get("danger").is_some()
            || rows.iter().any(|r| r.danger && values.contains(&r.value));
        if destructive {
            self.step = Step::Confirm(values);
            return Taken::Next;
        }
        self.stamp(answer)
    }

    /// What confirms a destructive pick, when the block names it.
    fn phrase(&self) -> Option<&str> {
        self.block.attrs.get("phrase").and_then(Attr::as_str)
    }

    /// A destructive pick of `values`, asked a second time.
    pub(super) fn confirm(&self, values: &[String]) -> String {
        let labels = self.labels(values).join(", ");
        let word = self.phrase().unwrap_or("yes");
        format!("{labels}: this cannot be undone. Type {word} to pick it: ")
    }

    pub(super) fn take_confirm(&mut self, values: Vec<String>, line: &str) -> Taken {
        let confirmed = match self.phrase() {
            Some(phrase) => line == phrase,
            None => line.eq_ignore_ascii_case("yes"),
        };
        if confirmed {
            return self.stamp(Answer::Pick(values));
        }
        self.step = Step::Pick;
        Taken::Refused("Not picked.".into())
    }
}
