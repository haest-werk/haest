//! One block asked of the human a line at a time: what to ask now
//! ([`Question::ask`]) and what a typed line does to it ([`Question::take`]).
//! No terminal in here: a TUI asks the same questions with its own input.
//!
//! Every answer is checked by the crate that writes the stamp
//! ([`Block::stamp`], [`Field::check`](anvil_md::Field::check)): a refusal
//! is said and the same step is asked again. A pick that holds a `!` row
//! (or a block written `danger`) is asked a second time before it stamps.

use std::collections::BTreeMap;

use anvil_md::{Answer, Attr, Block, FieldType, Kind, Stamp, StampOptions};
use haest::core::error::report;

use super::words::{about, picks};

/// What a typed line did to a [`Question`].
pub(crate) enum Taken {
    /// That step is answered: ask what [`Question::ask`] says now.
    Next,
    /// Not an answer the block takes, and why: say it, then ask what
    /// [`Question::ask`] says now (the same step).
    Refused(String),
    /// The block is answered: its stamp, and a line that tells the human
    /// what was taken (`Picked Staging.`).
    Stamped(Stamp, String),
}

/// One block being asked.
pub(crate) struct Question<'b> {
    block: &'b Block,
    step: Step,
    /// The block's rows are on the screen above, numbered: the question
    /// need not list them.
    drawn: bool,
    fields: BTreeMap<String, String>,
    notches: BTreeMap<String, i64>,
}

/// Where the question is.
#[derive(Clone)]
enum Step {
    Pick,
    /// These values hold a destructive row: asked a second time.
    Confirm(Vec<String>),
    Field(usize),
    Dial(usize),
}

impl<'b> Question<'b> {
    /// `block` asked from its start; `drawn`: its rows are on the screen.
    pub(crate) fn new(block: &'b Block, drawn: bool) -> Self {
        let step = match block.kind {
            Kind::Input => Step::Field(0),
            Kind::Scale => Step::Dial(0),
            _ => Step::Pick,
        };
        Self {
            block,
            step,
            drawn,
            fields: BTreeMap::new(),
            notches: BTreeMap::new(),
        }
    }

    /// What is asked now, the line the answer is typed on last.
    pub(crate) fn ask(&self) -> String {
        match &self.step {
            Step::Pick => self.pick(),
            Step::Confirm(values) => {
                let labels = self.labels(values).join(", ");
                let word = self.phrase().unwrap_or("yes");
                format!("{labels}: this cannot be undone. Type {word} to pick it: ")
            }
            Step::Field(i) => self.field(*i),
            Step::Dial(i) => self.dial(*i),
        }
    }

    /// The answer is typed hidden (a `secret` field): it never shows, and
    /// the stamp masks it.
    pub(crate) fn hidden(&self) -> bool {
        let Step::Field(i) = self.step else {
            return false;
        };
        self.block
            .fields
            .get(i)
            .is_some_and(|f| f.kind == FieldType::Secret)
    }

    /// `line`, typed at [`ask`](Self::ask). A refusal leaves the step as
    /// it was.
    pub(crate) fn take(&mut self, line: &str) -> Taken {
        let line = line.trim();
        match self.step.clone() {
            Step::Pick => self.take_pick(line),
            Step::Confirm(values) => {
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
            Step::Field(i) => self.take_field(i, line),
            Step::Dial(i) => self.take_dial(i, line),
        }
    }

    fn pick(&self) -> String {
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

    fn take_pick(&mut self, line: &str) -> Taken {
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

    fn field(&self, i: usize) -> String {
        let Some(field) = self.block.fields.get(i) else {
            return String::new();
        };
        let mut about = about(field);
        let on = self.block.defaulted().contains(&field.name.as_str());
        about.push(match field.kind {
            FieldType::Bool if on => "Enter keeps yes".into(),
            FieldType::Bool => "Enter keeps no".into(),
            _ if field.required => "required".into(),
            _ => "Enter skips".into(),
        });
        let lead = if i == 0 { self.lead() } else { String::new() };
        format!("{lead}{} ({}): ", field.label, about.join(", "))
    }

    fn take_field(&mut self, i: usize, line: &str) -> Taken {
        let Some(field) = self.block.fields.get(i) else {
            return self.filled();
        };
        let value = match (field.kind, line.to_ascii_lowercase().as_str()) {
            (_, "") => None,
            (FieldType::Bool, "y" | "yes" | "true") => Some("true"),
            (FieldType::Bool, "n" | "no" | "false") => Some("false"),
            (FieldType::Bool, _) => return Taken::Refused("Type y or n.".into()),
            _ => Some(line),
        };
        // What the stamp reads for a field left out: a switch `default=`
        // turned on stays on.
        let kept = self.block.defaulted().contains(&field.name.as_str());
        let read = value.or(kept.then_some("true")).unwrap_or("");
        if let Err(e) = field.check(read) {
            return Taken::Refused(format!("{}: {e}", field.label));
        }
        if let Some(value) = value {
            self.fields.insert(field.name.clone(), value.to_owned());
        }
        if i + 1 < self.block.fields.len() {
            self.step = Step::Field(i + 1);
            return Taken::Next;
        }
        self.filled()
    }

    fn dial(&self, i: usize) -> String {
        let Some(dial) = self.block.dials.get(i) else {
            return String::new();
        };
        let lead = if i == 0 { self.lead() } else { String::new() };
        let (left, right, value) = (&dial.left, &dial.right, dial.value);
        let steps = self.block.steps();
        format!("{lead}{left} 1 to {steps} {right} (Enter keeps {value}): ")
    }

    fn take_dial(&mut self, i: usize, line: &str) -> Taken {
        let Some(dial) = self.block.dials.get(i) else {
            return self.set();
        };
        let steps = i64::from(self.block.steps());
        // Enter keeps the notch the dial was written at.
        let notch = match line {
            "" => Some(i64::from(dial.value)),
            _ => line.parse::<i64>().ok(),
        };
        let Some(notch) = notch.filter(|n| (1..=steps).contains(n)) else {
            return Taken::Refused(format!("Type a whole number from 1 to {steps}."));
        };
        self.notches.insert(dial.name.clone(), notch);
        if i + 1 < self.block.dials.len() {
            self.step = Step::Dial(i + 1);
            return Taken::Next;
        }
        self.set()
    }

    /// The @input's stamp, of the fields typed.
    fn filled(&mut self) -> Taken {
        let fields = std::mem::take(&mut self.fields);
        self.stamp(Answer::Input(fields))
    }

    /// The @scale's stamp, of the dials set.
    fn set(&mut self) -> Taken {
        let notches = std::mem::take(&mut self.notches);
        self.stamp(Answer::Scale(notches))
    }

    /// The block's stamp for `answer`, or why it refuses it (the question
    /// starts over then).
    fn stamp(&mut self, answer: Answer) -> Taken {
        let said = match &answer {
            Answer::Pick(values) => format!("Picked {}.", self.labels(values).join(", ")),
            Answer::Input(_) => "Filled in.".to_owned(),
            _ => "Set.".to_owned(),
        };
        match self.block.stamp(&answer, &StampOptions::new()) {
            Ok(stamp) => Taken::Stamped(stamp, said),
            Err(refusal) => {
                *self = Self::new(self.block, self.drawn);
                Taken::Refused(report(&refusal))
            }
        }
    }

    /// The block's prompt on a line of its own, when it has one: the first
    /// thing a block's first question says.
    fn lead(&self) -> String {
        let prompt = self.block.prompt.trim();
        if prompt.is_empty() {
            String::new()
        } else {
            format!("{prompt}\n")
        }
    }

    /// The labels of the rows `values` name, in row order.
    fn labels(&self, values: &[String]) -> Vec<&str> {
        let rows = self.block.options.iter();
        let named = rows.filter(|r| values.contains(&r.value));
        named.map(|r| r.label.as_str()).collect()
    }
}

#[cfg(test)]
mod tests;
