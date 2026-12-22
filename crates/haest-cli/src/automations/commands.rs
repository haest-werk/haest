//! The commands that read and steer the permanent rules.

use std::path::{Path, PathBuf};

use haest::{
    automations::{Entry, rehearse},
    core::now_ms,
    runtime::check_automation,
};
use serde_json::{Map, Value, json};

use super::{
    Done,
    approve::yes,
    link::{self, Answer, Ask},
    program::Permanent,
    rules::{self, Kept, Places, Standing, is_name, is_yaml, read, yaml_files},
};
use crate::{
    ask,
    render::inert,
    say::{errln, outln},
};

/// What to do when the rules are approved and nothing runs them.
pub(super) const NOBODY: &str = "Nothing runs the rules now: haest automations install has them run at every login, haest automations serve runs them here.";

/// How much of a rule's log `show` ends with.
const LAST: usize = 5;

/// `text`, a line at a time, on stdout.
fn print(text: &str) {
    text.lines().for_each(|l| outln!("{}", inert(l)));
}

/// The rule on stdout, or its mistakes. A rule may be for a conversation or
/// a permanent one; a file among the permanent ones is one of those.
pub(super) fn check(at: &Places, file: &Path) -> Done {
    let text = read(file).map_err(|e| e.to_string())?;
    let name = file.file_stem().and_then(|stem| stem.to_str());
    let permanent = match name.filter(|_| is_among(at, file)) {
        Some(name) => return shown(file, rules::rule(name, &text).map(|r| r.to_yaml().into())),
        None => haest::automations::Rule::from_yaml(&text, &rules::host()),
    };
    let checked = match (check_automation(&text), permanent) {
        (Ok(rule), _) => Ok(rule),
        (_, Ok(rule)) => Ok(rule.to_yaml().into()),
        // It is meant for where it has fewer mistakes.
        (Err(here), Err(there)) => {
            let (here, there) = (here.to_string(), there.to_string());
            let fewer = there.lines().count() < here.lines().count();
            Err(if fewer { there } else { here })
        }
    };
    shown(file, checked)
}

fn shown(file: &Path, rule: Result<String, String>) -> Done {
    let rule = rule.map_err(|why| format!("{}: {why}", file.display()))?;
    print(&rule);
    Ok(())
}

/// `file` is one of the permanent rules' own.
fn is_among(at: &Places, file: &Path) -> bool {
    let dir = |path: &Path| path.canonicalize().ok();
    let parent = dir(file).and_then(|file| file.parent().map(PathBuf::from));
    parent.is_some() && parent == dir(&at.files)
}

/// What the supervisor says, when one runs.
fn status(at: &Places) -> Result<Option<Answer>, String> {
    link::ask(&at.control, &Ask::Look)
}

/// Where a rule stands, as one phrase.
fn standing(name: &str, kept: &Kept, answer: Option<&Answer>) -> String {
    let runs = answer.map(|answer| match answer.rules.get(name) {
        Some(status) => status.at(now_ms()),
        None => "it does not run: haest automations show says why".into(),
    });
    let runs = runs.unwrap_or_else(|| "nothing runs it".into());
    if let Some(problem) = &kept.problem {
        return format!("{runs}; its file does not read: {problem}");
    }
    match kept.standing() {
        Standing::New => "waits for your approval".into(),
        Standing::Approved => runs,
        Standing::Changed => format!("{runs}; its file changed since you approved it"),
        Standing::Ended => "ended".into(),
        Standing::Gone => "its file is gone".into(),
    }
}

pub(super) fn list(at: &Places, as_json: bool) -> Done {
    let answer = status(at)?;
    let all = at.rules().map_err(|e| e.to_string())?;
    let mut here = yaml_files(&at.cwd.join(".haest/automations")).unwrap_or_default();
    // The human is to paste it into a shell.
    here.retain(|name, _| is_name(name));
    if as_json {
        let rules = (all.iter()).map(|(name, kept)| about(name, kept, answer.as_ref()));
        outln!("{}", Value::Array(rules.collect()));
        return Ok(());
    }
    if all.is_empty() {
        errln!("No permanent automations. {}", how(at));
    }
    for (name, kept) in &all {
        let rule = rules::rule(name, kept.text());
        let about = match &rule {
            Ok(rule) => rule.description().map(|about| format!(": {about}")),
            Err(_) => Some(format!(
                ". It does not read: haest automations show {name} says why"
            )),
        };
        let standing = standing(name, kept, answer.as_ref());
        let line = format!("{name} ({standing}){}", about.unwrap_or_default());
        outln!("{}", inert(&line));
    }
    if answer.is_none() && all.values().any(|kept| kept.runs().is_some()) {
        errln!("{NOBODY}");
    }
    if !here.is_empty() {
        errln!("This repository brings these along. None runs unless you approve it:");
        for path in here.values() {
            let path = path.strip_prefix(&at.cwd).unwrap_or(path).display();
            errln!("  haest automations approve {}", inert(&path.to_string()));
        }
    }
    Ok(())
}

fn how(at: &Places) -> String {
    format!(
        "Each is a file {}/<name>.yml that you approve (haest automations approve <name>).",
        at.files.display()
    )
}

/// A rule as `--json` shows it.
fn about(name: &str, kept: &Kept, answer: Option<&Answer>) -> Value {
    let rule = rules::rule(name, kept.text());
    json!({
        "name": name,
        "standing": kept.standing().word(),
        "description": rule.as_ref().ok().and_then(|rule| rule.description()),
        "problem": rule.as_ref().err(),
        "status": answer.and_then(|answer| answer.rules.get(name)),
    })
}

fn find(at: &Places, name: &str) -> Result<Kept, String> {
    let mut all = at.rules().map_err(|e| e.to_string())?;
    all.remove(name).ok_or_else(|| {
        let known: Vec<_> = all.keys().map(String::as_str).collect();
        let known = match known.as_slice() {
            [] => how(at),
            known => format!("There are: {}.", known.join(", ")),
        };
        format!("No permanent automation `{name}`. {known}")
    })
}

fn entries(at: &Places, name: &str) -> Result<Vec<Entry>, String> {
    let store = at.store().map_err(|e| e.to_string())?;
    store.log(name).map_err(|e| e.to_string())
}

pub(super) fn show(at: &Places, name: &str, as_json: bool) -> Done {
    let (kept, answer) = (find(at, name)?, status(at)?);
    let mut log = entries(at, name)?;
    log.drain(..log.len().saturating_sub(LAST));
    let rule = rules::rule(name, kept.text());
    if as_json {
        let mut all = about(name, &kept, answer.as_ref());
        all["rule"] = json!(rule.as_ref().ok().map(|rule| rule.to_yaml()));
        all["log"] = json!(log);
        outln!("{all}");
        return Ok(());
    }
    print(&format!(
        "{name}: {}\n",
        standing(name, &kept, answer.as_ref())
    ));
    outln!();
    match &rule {
        Ok(rule) => print(rule.to_yaml()),
        Err(why) => print(&format!("It does not read: {why}")),
    }
    if !log.is_empty() {
        outln!();
        log.iter().for_each(|entry| print(&entry.to_string()));
    }
    Ok(())
}

pub(super) fn log(at: &Places, name: &str, as_json: bool) -> Done {
    let log = entries(at, name)?;
    if log.is_empty() {
        find(at, name)?;
        errln!("It heard nothing yet.");
    }
    for entry in log {
        if as_json {
            outln!("{}", json!(entry));
        } else {
            print(&entry.to_string());
        }
    }
    Ok(())
}

/// The file a command was given.
pub(super) struct Asked {
    pub name: String,
    pub text: String,
    /// It is one of the permanent rules' own, not one from elsewhere.
    pub own: bool,
}

/// The file `rule` stands for: a path, or a permanent rule's name.
pub(super) fn file_of(at: &Places, rule: &str) -> Result<Asked, String> {
    let path = Path::new(rule);
    if !is_yaml(path) && !rule.contains('/') {
        let kept = find(at, rule)?;
        let file = (kept.file).ok_or_else(|| format!("The file of `{rule}` is gone."))?;
        return match kept.problem {
            Some(problem) => Err(problem),
            None => Ok(Asked {
                name: rule.to_string(),
                text: file.1,
                own: true,
            }),
        };
    }
    let path = at.cwd.join(path);
    let text = read(&path).map_err(|e| e.to_string())?;
    let name = path.file_stem().and_then(|stem| stem.to_str());
    let name = name.ok_or_else(|| format!("{} is no rule's name", path.display()))?;
    Ok(Asked {
        name: name.to_string(),
        text,
        own: is_among(at, &path),
    })
}

pub(super) async fn test(at: &Places, rule: &str) -> Done {
    let Asked { name, text, own } = file_of(at, rule)?;
    let rule = rules::rule(&name, &text)?;
    // Whoever wrote it, its polls are commands, and run as the human.
    if !own {
        ask::interactive(false).map_err(|why| {
            format!("Its polls would run as you and it is none of your rules, so a person says yes first, and {why}.")
        })?;
        rule.to_yaml()
            .lines()
            .for_each(|l| errln!("  {}", inert(l)));
        if !yes(&format!("Run the polls of {name} now, as you?")).await {
            return Err("Not tried.".into());
        }
    }
    std::env::set_current_dir(&at.home).map_err(|e| e.to_string())?;
    let program = Permanent::new(at.clone().into(), None);
    for line in rehearse(&program, rule, &at.home).await {
        print(&line);
    }
    Ok(())
}

/// Ask the supervisor, and say `said` once it is done.
pub(super) fn tell(at: &Places, ask: &Ask, said: &str) -> Done {
    match link::ask(&at.control, ask)? {
        None => Err(NOBODY.into()),
        Some(Answer {
            error: Some(why), ..
        }) => Err(why),
        Some(_) => {
            errln!("{}", inert(said));
            Ok(())
        }
    }
}

pub(super) fn run(at: &Places, name: String, inputs: &[String]) -> Done {
    let given = inputs.iter().map(|word| {
        let (name, value) = (word.split_once('='))
            .ok_or_else(|| format!("An input is `name=value`, and `{word}` is not."))?;
        Ok((name.to_string(), Value::from(value)))
    });
    let inputs = given.collect::<Result<Map<_, _>, String>>()?;
    let said = format!("{name} runs: haest automations log {name} shows how it goes.");
    tell(at, &Ask::Run { name, inputs }, &said)
}

pub(super) fn dispatch(at: &Places, kind: String, payload: Option<&str>) -> Done {
    let payload = payload.map_or(Ok(json!({})), serde_json::from_str);
    let payload = payload.map_err(|e| format!("The payload is not JSON: {e}"))?;
    let said = format!("Sent {kind}.");
    tell(at, &Ask::Dispatch { kind, payload }, &said)
}
