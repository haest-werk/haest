//! A pick from a @choice's or a @gallery's rows ([`Question::pick`]), and a
//! destructive one asked a second time ([`Question::confirm`]).

use anvil_md::{Answer, Attr, Stamp};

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
        let destructive = self.block.attrs.get("danger").is_some()
            || rows.iter().any(|r| r.danger && values.contains(&r.value));
        // Only an answer the block takes is confirmed: the refusal comes
        // first, and the stamp made then is the one confirmed.
        match self.stamp(Answer::Pick(values.clone())) {
            Taken::Stamped(stamp, said) if destructive => {
                self.step = Step::Confirm(Picked {
                    values,
                    stamp,
                    said,
                });
                Taken::Next
            }
            taken => taken,
        }
    }

    /// What confirms a destructive pick, when the block names it.
    fn phrase(&self) -> Option<&str> {
        self.block.attrs.get("phrase").and_then(Attr::as_str)
    }

    /// A destructive pick, asked a second time.
    pub(super) fn confirm(&self, picked: &Picked) -> String {
        let labels = self.labels(&picked.values).join(", ");
        let word = self.phrase().unwrap_or("yes");
        format!("{labels}: this cannot be undone. Type {word} to pick it: ")
    }

    pub(super) fn take_confirm(&mut self, picked: Picked, line: &str) -> Taken {
        let confirmed = match self.phrase() {
            Some(phrase) => line == phrase,
            None => line.eq_ignore_ascii_case("yes"),
        };
        if confirmed {
            return Taken::Stamped(picked.stamp, picked.said);
        }
        self.step = Step::Pick;
        Taken::Refused("Not picked.".into())
    }
}

/// A destructive pick the block took ([`Step::Confirm`]): its values, the
/// stamp made of them, and what the human is told once it is confirmed.
#[derive(Clone)]
pub(super) struct Picked {
    values: Vec<String>,
    stamp: Stamp,
    said: String,
}
