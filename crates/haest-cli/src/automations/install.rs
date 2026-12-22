//! `haest automations install`: the supervisor as a service of the user's
//! own, under launchd on macOS and systemd elsewhere. No secret goes into
//! its file, which any program of the user's can read.

// The tests read both files, whatever they run on.
#[cfg(any(test, target_os = "macos"))]
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "only its file is tested here")
)]
mod launchd;
#[cfg(any(test, not(target_os = "macos")))]
#[cfg_attr(
    target_os = "macos",
    expect(dead_code, reason = "only its file is tested here")
)]
mod systemd;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
use self::launchd as system;
#[cfg(not(target_os = "macos"))]
use self::systemd as system;
use super::{
    Done,
    link::{self, Ask},
    rules::{Places, private_dir, write},
};
use crate::{render::inert, say::errln};

/// How long the system has to start it.
const STARTS: Duration = Duration::from_secs(20);

/// The service: what runs, and in which environment.
struct Service {
    command: Vec<String>,
    env: Vec<(String, String)>,
    home: String,
    /// Where launchd writes what it says; systemd has the journal.
    #[cfg_attr(
        not(any(test, target_os = "macos")),
        expect(dead_code, reason = "systemd has the journal")
    )]
    log: String,
}

pub(super) fn install(at: &Places) -> Done {
    let service = Service::of(at)?;
    private_dir(&at.kept).map_err(|e| e.to_string())?;
    let path = system::path(&at.home);
    // A dir of the user's, of which other programs read the files.
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let _ = system::stop(&path);
    if link::ask(&at.control, &Ask::Look)?.is_some() {
        return Err("The rules run already, in a haest automations serve started by hand. Stop that one first.".into());
    }
    write(&path, &system::file(&service)).map_err(|e| e.to_string())?;
    system::start(&path)?;
    let since = Instant::now();
    while link::ask(&at.control, &Ask::Look)?.is_none() {
        if since.elapsed() > STARTS {
            return Err(format!(
                "It is installed ({}) and did not start. {}",
                path.display(),
                system::log(&service)
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    errln!(
        "The approved rules run now, and at every login ({}).",
        inert(&path.display().to_string())
    );
    errln!("{}", inert(&system::log(&service)));
    keys();
    Ok(())
}

pub(super) fn uninstall(at: &Places) -> Done {
    let path = system::path(&at.home);
    if !path.exists() {
        return Err("Nothing is installed.".into());
    }
    let stopped = system::stop(&path);
    std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    // One that was not running cannot be stopped, and need not be.
    if link::ask(&at.control, &Ask::Look)?.is_some() {
        stopped?;
    }
    errln!("The rules do not run any more. Their files and approvals stay.");
    Ok(())
}

/// Say which keys a rule's session will miss: they are in this environment
/// alone.
fn keys() {
    let missing: Vec<_> = (std::env::vars_os())
        .filter_map(|(name, _)| name.into_string().ok())
        .filter(|name| name.ends_with("_API_KEY"))
        .filter(|name| std::env::var_os(format!("{name}_COMMAND")).is_none())
        .collect();
    if !missing.is_empty() && wrapper().is_none() {
        errln!(
            "Note: {} is set in this shell alone, so a rule's `uses: session` does not have it. Set {}_COMMAND to a command that prints it, and install again.",
            missing.join(", "),
            missing[0]
        );
    }
}

/// The `haest` on PATH when it is another program than this one: it starts
/// this one with what it needs, keys too.
fn wrapper() -> Option<PathBuf> {
    let this = std::env::current_exe().ok()?.canonicalize().ok()?;
    let found = on_path()?;
    (found.canonicalize().ok()? != this).then_some(found)
}

/// The `haest` the human starts.
pub(super) fn on_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let mut all = std::env::split_paths(&path).map(|dir| dir.join("haest"));
    all.find(|path| path.is_file())
}

/// A variable that says where things are, or how to ask for a key: never
/// what a key is.
fn is_carried(name: &str) -> bool {
    matches!(
        name,
        "PATH" | "LANG" | "XDG_CONFIG_HOME" | "XDG_DATA_HOME" | "HAEST_PROFILE" | "HAEST_MODEL"
    ) || name.ends_with("_API_KEY_COMMAND")
}

impl Service {
    fn of(at: &Places) -> Result<Self, String> {
        let this = std::env::current_exe().map_err(|e| e.to_string())?;
        // Its place on PATH outlives an update that has a directory for
        // each version.
        let same = on_path().filter(|path| path.canonicalize().ok() == this.canonicalize().ok());
        let text = |path: &Path| {
            (path.to_str().map(String::from)).ok_or(format!("{} is not UTF-8", path.display()))
        };
        let mut command = vec![text(&same.unwrap_or(this))?];
        command.extend(["automations", "serve"].map(String::from));
        for (flag, dir) in [
            ("--config-dir", &at.config_dir),
            ("--data-dir", &at.data_dir),
            ("--control-dir", &at.control),
        ] {
            command.push(format!("{flag}={}", text(dir)?));
        }
        let env = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .filter(|(name, _)| is_carried(name));
        let mut env: Vec<_> = env.collect();
        env.sort();
        Ok(Self {
            command,
            env,
            home: text(&at.home)?,
            log: text(&at.kept.join("serve.log"))?,
        })
    }
}

/// Run `program` to its end; what it said when it failed.
fn call(program: &str, args: &[&str]) -> Done {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output();
    let out = out.map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(format!("{program} {}: {why}", args.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_s_file_carries_no_key_and_quotes_what_it_names() {
        for (name, goes) in [
            ("PATH", true),
            ("ANTHROPIC_API_KEY_COMMAND", true),
            ("ANTHROPIC_API_KEY", false),
            ("HAEST_ENV", false),
            ("HAEST_BROKER_TOKEN", false),
            ("PROMPT_COMMAND", false),
        ] {
            assert_eq!(is_carried(name), goes, "{name}");
        }
        let service = Service {
            command: vec!["/a b/haest".into(), "--data-dir=/x&<y>/100%".into()],
            env: vec![("PATH".into(), "/bin:/a\"b".into())],
            home: "/home/me".into(),
            log: "/x/serve.log".into(),
        };
        let has = |file: String, parts: [&str; 3]| {
            for part in parts {
                assert!(file.contains(part), "{part}: {file}");
            }
        };
        has(
            launchd::file(&service),
            [
                "<string>/a b/haest</string><string>--data-dir=/x&amp;&lt;y&gt;/100%</string>",
                "<key>PATH</key><string>/bin:/a\"b</string>",
                "<key>StandardErrorPath</key><string>/x/serve.log</string>",
            ],
        );
        has(
            systemd::file(&service),
            [
                "ExecStart=\"/a b/haest\" \"--data-dir=/x&<y>/100%%\"\n",
                "Environment=\"PATH=/bin:/a\\\"b\"\n",
                "WorkingDirectory=/home/me\n",
            ],
        );
    }
}
