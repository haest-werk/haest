//! `env`, and the `secrets` that may stand in it: commands that print a
//! value a step needs and nobody else may read.

use super::{
    Script,
    reader::{Fields, Reader},
    scope::Scope,
    template::Template,
};
use crate::{
    problem::{ProblemKind, nearest},
    yaml::Value,
};

/// The most names of an `env`, and of `secrets`.
const MAX_NAMES: usize = 100;

/// A value the rule does not have: `command` prints it when a step that
/// needs it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Secret {
    name: String,
    pub(crate) command: Script,
}

/// What a name of an `env` stands for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Var {
    Data(Template),
    Secret(Secret),
}

impl Var {
    /// It as the rule has it.
    pub(super) fn written(&self) -> String {
        match self {
            Self::Data(value) => value.written(),
            Self::Secret(secret) => format!("${{{{ secrets.{} }}}}", secret.name),
        }
    }
}

/// Whether an environment variable says which program runs, or what a shell
/// or a loader reads before the command: data never goes into one. It names
/// those of the shells and the common languages; a tool may have others.
fn chooses(name: &str) -> bool {
    const NAMES: [&str; 18] = [
        "BASHOPTS",
        "BASH_ENV",
        "CDPATH",
        "ENV",
        "GIT_SSH_COMMAND",
        "IFS",
        "NODE_OPTIONS",
        "NODE_PATH",
        "PATH",
        "PERL5LIB",
        "PERL5OPT",
        "PROMPT_COMMAND",
        "PS4",
        "PYTHONPATH",
        "RUBYLIB",
        "RUBYOPT",
        "SHELLOPTS",
        "ZDOTDIR",
    ];
    NAMES.contains(&name) || name.starts_with("LD_") || name.starts_with("DYLD_")
}

/// The name in `${{ secrets.NAME }}`.
fn asked(value: &Value) -> Option<&str> {
    let (Value::Text(text) | Value::Quoted(text)) = value else {
        return None;
    };
    let inner = text.trim().strip_prefix("${{")?.strip_suffix("}}")?;
    inner.trim().strip_prefix("secrets.").map(str::trim)
}

impl Reader<'_> {
    /// `secrets`: a command for each name.
    pub(super) fn secrets(&mut self, fields: &Fields<'_>, shell: &Script) -> Vec<Secret> {
        let Some(at) = fields.get("secrets") else {
            return Vec::new();
        };
        if !self.host.secrets {
            let what = "left out here: a command can get what it needs itself, as `$(command)`";
            self.expected::<()>(&at, what);
            return Vec::new();
        }
        let Some(named) = self.open_map(&at) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (name, at) in named.all() {
            if !is_name(name) || found.len() == MAX_NAMES {
                let what = format!("{MAX_NAMES} names at most, of letters, digits and `_`");
                self.expected::<()>(&at, &what);
                break;
            }
            let Some(run) = self.command_text(&at) else {
                continue;
            };
            let command = Script {
                run,
                ..shell.clone()
            };
            let name = name.to_string();
            found.push(Secret { name, command });
        }
        found
    }

    /// `env`: names a shell takes.
    pub(super) fn env(
        &mut self,
        fields: &Fields<'_>,
        scope: &Scope<'_>,
        secrets: &[Secret],
    ) -> Vec<(String, Var)> {
        let Some(at) = fields.get("env") else {
            return Vec::new();
        };
        if matches!(&at.node.value, Value::Map(entries) if entries.len() > MAX_NAMES) {
            self.expected::<()>(&at, &format!("{MAX_NAMES} names at most"));
            return Vec::new();
        }
        let Some(named) = self.open_map(&at) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (name, value) in named.all() {
            if !is_name(name) {
                self.expected::<()>(&at, &format!("names a shell takes: `{name}` is not one"));
            }
            let var = match asked(&value.node.value) {
                Some(secret) => match secrets.iter().find(|s| s.name == secret) {
                    Some(secret) => Some(Var::Secret(secret.clone())),
                    None => {
                        let nearest = nearest(secret, secrets.iter().map(|s| s.name.as_str()));
                        let key = format!("secrets.{secret}");
                        self.wrong(&value, ProblemKind::UnknownKey { key, nearest });
                        None
                    }
                },
                None => self.template(&value, scope).map(Var::Data),
            };
            if chooses(name) && !matches!(var, None | Some(Var::Data(Template::Plain(_)))) {
                self.wrong(&at, ProblemKind::ChoosesWhatRuns { name: name.into() });
            }
            found.extend(var.map(|var| (name.to_string(), var)));
        }
        found
    }
}

/// Whether a shell takes `name` for a variable.
fn is_name(name: &str) -> bool {
    let good = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    good && !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())
}
