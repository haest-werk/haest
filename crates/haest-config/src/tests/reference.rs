//! `docs/settings.md`, written from the registry: every setting in its three
//! spellings with its example, what it takes, its default and where it may be
//! set; then the built-in profiles. The doc on disk must be what this writes,
//! and each example must read the same in all three spellings.
//! `HAEST_BLESS=1 cargo test -p haest-config reference` rewrites the doc.

mod markdown;

use std::fmt::Write;

use toml::Value;

use super::*;
use crate::{
    profiles::BUILTIN,
    registry::{Def, Scope, project_limit, takes_all, up_to, whole_up_to},
    value::var_parts,
};

const DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/settings.md");

const INTRO: &str = "# haest settings

<!-- Written from the settings registry (crates/haest-config/src/registry.rs).
     Edit the registry, then rewrite this file:
     HAEST_BLESS=1 cargo test -p haest-config reference -->

haest starts bare: no tools, no instruction files, no skills, no MCP, no mods,
in the sandbox, with every brake on. Each setting below turns one thing on or
sets one value: a model, a cap, a path.

A setting has one name, written three ways: a key in a TOML config file, a
`HAEST_*` variable, a flag. Each layer wins over the ones before it:

1. the defaults below
2. your `~/.config/haest/config.toml` (`$XDG_CONFIG_HOME/haest`, or `config_dir`)
3. the nearest `.haest/config.toml` from the working dir up, inside `trusted_dirs` only
4. the profile `profile` names
5. `HAEST_*` variables
6. flags

`haest settings` shows what a run gets and where each value came from; it takes
the same flags. [environment.md](environment.md) covers what haest reads from
its environment and what a process it starts gets. [examples/](examples/) has
whole config files.
";

/// What a value of this kind looks like.
fn takes(def: &Def) -> String {
    let words = |w: &[&str]| {
        w.iter()
            .map(|w| format!("`{w}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match def.kind {
        Kind::Bool => {
            "`true` or `false` (also `1`/`0`, `on`/`off`, `yes`/`no`); a flag alone is `true`"
                .into()
        }
        Kind::Number if whole_up_to(def.key).is_some() => "a whole number, 0 or more".into(),
        Kind::Number => match up_to(def.key) {
            Some(max) => format!("a number from 0 to {max}"),
            None => "a number, 0 or more".into(),
        },
        Kind::Text => "text".into(),
        Kind::Url => "a URL; one with an `@` past its host is refused: a URL parser ends the host at the first `/`, `?` or `#`, so a password holding one would send the rest of it, and the host after the `@`, to another host. Percent-encode the password (`/` as `%2F`, `?` as `%3F`, `#` as `%23`, `\\` as `%5C`, `@` as `%40`). A URL with an `@` meant for its path or query cannot be used as it is: `%40` there makes another URL, which the server may or may not read the same. One with no host is refused too (`wss:///agents` or `wss://:8443/agents`, what an empty `${HOST}` makes): a parser takes the first part of its path for the host, or dials nothing".into(),
        Kind::Path => "a directory: `~/x` is under your home dir, `x` under the working dir".into(),
        Kind::Choice(w) => format!("one of {}", words(w)),
        Kind::List(Some(w)) if takes_all(def.key) => {
            format!("a list of {}; `all` (every one) or `none`", words(w))
        }
        Kind::List(Some(w)) => format!(
            "a list of {}, each named (no `all`: it would take the ones a later haest adds); `none`",
            words(w)
        ),
        Kind::List(None) => "a list: comma-separated, or a TOML array; `none` is empty".into(),
        Kind::Patterns => "a list of names, each exact (`Bash`) or a prefix ending in `*` (`mcp__github__*`): comma-separated, or a TOML array; `none` is empty. A regular expression is refused (`Edit|Write` is two names), and so is a `*` anywhere but the end".into(),
        Kind::ModelPatterns => "a list of model specs, each exact (`anthropic:claude-haiku-5-5`) or a prefix ending in `*` (`openrouter:meta/*`): comma-separated, or a TOML array; `none` is empty. A regular expression is refused, and so is a `*` anywhere but the end".into(),
        Kind::Vars => {
            "`NAME=VALUE`, or `NAME` for haest's own value; repeat the flag for more".into()
        }
        Kind::Table => format!(
            "a table: `[{0}]` in a file; in a variable or a flag, its keys as TOML (`key = value` lines, or `{{ key = value }}`), the flag repeated for more. Each layer merges into the ones before it, key by key",
            def.key
        ),
    }
}

fn set_in(def: &Def) -> String {
    let set_in = scope_says(def);
    match project_limit(def.key) {
        Some(limit) => format!("{set_in}; {}", limit.says),
        None => set_in.into(),
    }
}

fn scope_says(def: &Def) -> &'static str {
    match (def.scope, def.profile_may_set()) {
        (Scope::Any, true) => {
            "a config file (yours, or a trusted project's), a profile, its variable, its flag"
        }
        (Scope::Any, false) => {
            "a config file (yours, or a trusted project's), its variable, its flag; not inside a profile"
        }
        (Scope::User, _) => {
            "your own config file, its variable, its flag; never a project's file or a profile"
        }
        (Scope::Process, _) => "its variable or its flag only, never a config file",
    }
}

fn default_of(def: &Def) -> String {
    match Config::bare("<cwd>", "~").get(def.key).as_deref() {
        None if def.kind == Kind::Vars => "none".into(),
        // A table of lists (`hooks`: each event's entries) holds none.
        None if def.kind == Kind::Table && lists_only(def.example) => "none".into(),
        None if def.kind == Kind::Table => "every key at the default given above".into(),
        None => match tool_default(def.key) {
            Some(own) => format!("unset: the tool's own, {own}"),
            None => "unset".into(),
        },
        Some("") => "none".into(),
        Some(v) => format!("`{v}`"),
    }
}

/// Every key of the table `example` holds a list.
fn lists_only(example: &str) -> bool {
    let table = crate::table::parse(example).expect("the example is a table");
    table.values().all(Value::is_array)
}

/// What a key left unset means when the tool, not the config, holds the
/// default: the reader sees the real value, read from the tool itself.
fn tool_default(key: &str) -> Option<String> {
    use haest_tools::{DEFAULT_IMAGE_MODEL, DEFAULT_IMAGE_MODELS};
    match key {
        "image_model" => Some(format!("`{DEFAULT_IMAGE_MODEL}`")),
        "image_models" => Some(DEFAULT_IMAGE_MODELS.map(|m| format!("`{m}`")).join(", ")),
        _ => None,
    }
}

/// The help as a sentence of markdown, then the reference's own detail in the
/// same paragraph.
fn help(def: &Def) -> String {
    let mut text = escape_lt(def.help);
    if !text.ends_with('.') {
        text.push('.');
    }
    if let Some(detail) = def.detail {
        text = format!("{text}\n{}", escape_lt(detail));
    }
    text
}

/// `text` with each `<` outside a code span as `&lt;`, so a `<name>` does not
/// read as a tag. Inside one markdown shows an entity as it is, so `<` stays.
/// A span runs from one backtick to the next: the registry writes no longer
/// run, and `markdown`'s tests read the doc as CommonMark does.
fn escape_lt(text: &str) -> String {
    text.split('`')
        .enumerate()
        .map(|(i, part)| match i % 2 {
            0 => part.replace('<', "&lt;"),
            _ => part.into(),
        })
        .collect::<Vec<_>>()
        .join("`")
}

/// The example as a config file says it; None when no file may set it.
fn toml_line(def: &Def) -> Option<String> {
    let raw = def.example;
    let string = |s: &str| Value::String(s.into()).to_string();
    Some(match def.kind {
        _ if def.scope == Scope::Process => return None,
        Kind::Bool | Kind::Number => format!("{} = {raw}", def.key),
        Kind::List(_) | Kind::Patterns | Kind::ModelPatterns => {
            let items = raw.split(',').map(|s| Value::String(s.into())).collect();
            format!("{} = {}", def.key, Value::Array(items))
        }
        Kind::Vars => {
            let (name, value) = var_parts(raw);
            format!("[{}]\n{name} = {}", def.key, string(value))
        }
        Kind::Table => {
            let table = crate::table::parse(raw).expect("the example is a table");
            let file = toml::Table::from_iter([(def.key.to_string(), Value::Table(table))]);
            toml::to_string(&file)
                .expect("a table")
                .trim_end()
                .to_string()
        }
        Kind::Text | Kind::Url | Kind::Path | Kind::Choice(_) => {
            format!("{} = {}", def.key, string(raw))
        }
    })
}

/// `raw` as a shell word: bare when it is safe, else single-quoted.
fn sh(raw: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_-./:,=@%+".contains(c);
    if !raw.is_empty() && raw.chars().all(safe) {
        return raw.into();
    }
    format!("'{}'", raw.replace('\'', r"'\''"))
}

fn flag_line(def: &Def) -> String {
    let long = format!("--{}", def.flag());
    match (def.kind, def.short) {
        // A switch alone is on; off needs the `=`.
        (Kind::Bool, _) if def.example == "true" => long,
        (Kind::Bool, _) => format!("{long}={}", def.example),
        (_, Some(c)) => format!("{long} {0}   or   -{c} {0}", sh(def.example)),
        (_, None) => format!("{long} {}", sh(def.example)),
    }
}

fn setting(out: &mut String, def: &Def) {
    let file = toml_line(def)
        .map(|l| l.replace('\n', "\n              "))
        .unwrap_or_else(|| "(not in a file)".into());
    let _ = write!(
        out,
        "\n### `{}`\n\n{}\n\n- Takes: {}\n- Default: {}\n- Set in: {}\n\n```text\nconfig.toml   {file}\nvariable      {}={}\nflag          {}\n```\n",
        def.key,
        help(def),
        takes(def),
        default_of(def),
        set_in(def),
        def.env(),
        sh(def.example),
        flag_line(def),
    );
}

fn profiles(out: &mut String) {
    out.push_str("\n## Profiles\n\n`profile` picks a named set of settings. It sits over the config files and\nunder the variables and flags. A `[profiles.<name>]` table in a config file\nadds to a built-in profile (its keys win) or makes a new one:\n\n```toml\nprofile = \"review\"\n\n[profiles.review]\ntools = [\"read\", \"grep\", \"glob\"]\n```\n\n[`profile`](#profile) says what each built-in profile is for.\n");
    for profile in BUILTIN {
        let _ = write!(
            out,
            "\n### `{}` (built in)\n\n| Setting | Value |\n|---|---|\n",
            profile.name
        );
        for (key, value) in profile.entries() {
            let _ = writeln!(out, "| [`{key}`](#{key}) | `{value}` |");
        }
    }
}

/// The whole doc: a group is a run of rows side by side in the registry.
fn reference() -> String {
    let groups: Vec<&[Def]> = DEFS.chunk_by(|a, b| a.group == b.group).collect();
    let mut out = INTRO.to_string();
    out.push_str("\n| Group | Settings |\n|---|---|\n");
    for rows in &groups {
        let keys: Vec<String> = rows
            .iter()
            .map(|d| format!("[`{0}`](#{0})", d.key))
            .collect();
        let _ = writeln!(out, "| {} | {} |", rows[0].group, keys.join(", "));
    }
    out.push_str("| [Profiles](#profiles) | the built-in ones, and your own |\n");
    for rows in &groups {
        let _ = writeln!(out, "\n## {}", rows[0].group);
        rows.iter().for_each(|d| setting(&mut out, d));
    }
    profiles(&mut out);
    out
}

#[test]
fn the_settings_reference_is_what_the_registry_writes() {
    let doc = reference();
    if std::env::var_os("HAEST_BLESS").is_some() {
        std::fs::write(DOC, &doc).unwrap();
    }
    let on_disk = std::fs::read_to_string(DOC).unwrap_or_default();
    assert!(
        on_disk == doc,
        "docs/settings.md is not what the registry writes: HAEST_BLESS=1 cargo test -p haest-config reference"
    );
}

/// A group's rows sit side by side in the registry, so the reference lists
/// each group once, in its index and as one section. A row placed apart is
/// named, with the row its group's others end at.
#[test]
fn each_group_is_one_run_of_rows() {
    let mut runs: Vec<&[Def]> = Vec::new();
    for run in DEFS.chunk_by(|a, b| a.group == b.group) {
        let group = run[0].group;
        if let Some(earlier) = runs.iter().find(|r| r[0].group == group) {
            panic!(
                "`{}` is in the group {group:?}, apart from its other rows: move it beside `{}` in registry.rs",
                run[0].key,
                earlier[earlier.len() - 1].key,
            );
        }
        runs.push(run);
    }
}

/// What the reference shows for a setting is one value, however it is spelled.
#[tokio::test]
async fn each_example_reads_the_same_from_a_file_a_variable_and_a_flag() {
    for def in DEFS {
        let flag = run("/w", &[], &[], &[(def.key, def.example)]).await;
        let flag = flag.unwrap_or_else(|e| panic!("{}: {e}", def.key)).config;
        let var = run("/w", &[], &[(&def.env(), def.example)], &[]).await;
        assert_eq!(var.unwrap().config, flag, "{}", def.key);
        if let Some(line) = toml_line(def) {
            let file = run("/w", &[(USER_FILE, &line)], &[], &[]).await;
            let file = file.unwrap_or_else(|e| panic!("{}: {line}: {e}", def.key));
            assert_eq!(file.config, flag, "{}: {line}", def.key);
        }
    }
}
