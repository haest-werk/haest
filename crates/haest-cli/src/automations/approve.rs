//! `haest automations approve`: the one place where a permanent rule is let
//! loose, by a person at a terminal.

use similar::{ChangeTag, TextDiff};

use super::{
    Done,
    commands::{NOBODY, file_of},
    link::{self, Ask},
    rules::{self, Places, Standing, write},
};
use crate::{ask, render::inert, say::errln};

pub(super) async fn approve(at: &Places, asked: &str) -> Done {
    let (name, text) = file_of(at, asked)?;
    let rule = rules::rule(&name, &text)?;
    let kept = at.rules().map_err(|e| e.to_string())?.remove(&name);
    let kept = kept.unwrap_or_default();
    // What was read here is what is shown, and what will run.
    let (own, same) = match &kept.file {
        Some((path, was)) => (path.clone(), *was == text),
        None => (at.files.join(format!("{name}.yml")), false),
    };
    if same && kept.standing() == Standing::Approved {
        errln!("{name} is approved already.");
        return poke(at, &name);
    }
    ask::interactive(false).map_err(|why| {
        format!("A rule is approved by a person, and {why}. Run haest automations approve {name} in a terminal.")
    })?;
    let was = kept.approved.as_ref().map(|approved| {
        let was = rules::rule(&name, &approved.text);
        was.map_or_else(|_| approved.text.clone(), |rule| rule.to_yaml().into())
    });
    match was {
        None => (rule.to_yaml().lines()).for_each(|l| errln!("  {}", inert(l))),
        Some(was) => changes(&was, rule.to_yaml()),
    }
    if !same && kept.file.is_some() {
        errln!(
            "It takes the place of {}.",
            inert(&own.display().to_string())
        );
    }
    errln!(
        "\nFrom then on it runs by itself, as you, whenever it is triggered. Nothing asks again until its file changes."
    );
    errln!("Approve {name}? [y/N]");
    let answer = ask::read_answer().await.unwrap_or_default();
    if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        return Err("Not approved.".into());
    }
    if !same {
        write(&own, &text).map_err(|e| e.to_string())?;
        errln!("Copied to {}.", inert(&own.display().to_string()));
    }
    at.approve(&name, &text).map_err(|e| e.to_string())?;
    poke(at, &name)
}

/// What an edit changed, whole: every line, the new and the gone marked.
fn changes(was: &str, now: &str) {
    for change in TextDiff::from_lines(was, now).iter_all_changes() {
        let mark = match change.tag() {
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
            ChangeTag::Equal => ' ',
        };
        errln!("{mark} {}", inert(change.value().trim_end()));
    }
}

/// Have the supervisor look now, and say whether it runs.
fn poke(at: &Places, name: &str) -> Done {
    match link::ask(&at.control, &Ask::Look)? {
        None => errln!("{name} is approved. {NOBODY}"),
        Some(answer) if answer.rules.contains_key(name) => errln!("{name} runs."),
        Some(_) => {
            let kept = at.rules().map_err(|e| e.to_string())?.remove(name);
            if kept.is_none_or(|kept| kept.standing() != Standing::Ended) {
                return Err(format!(
                    "{name} is approved and does not run: the supervisor's log says why."
                ));
            }
            errln!("{name} is over already: nothing can wake it any more.");
        }
    }
    Ok(())
}

pub(super) fn revoke(at: &Places, name: &str) -> Done {
    let known = at.rules().map_err(|e| e.to_string())?;
    if !known.contains_key(name) {
        return Err(format!("No permanent automation `{name}`."));
    }
    at.revoke(name).map_err(|e| e.to_string())?;
    // Without a supervisor, nothing else forgets where it stood.
    if link::ask(&at.control, &Ask::Look)?.is_none() {
        let store = at.store().map_err(|e| e.to_string())?;
        store.remove(name).map_err(|e| e.to_string())?;
    }
    errln!("{name} does not run any more. Its file stays.");
    Ok(())
}
