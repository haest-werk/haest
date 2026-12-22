//! The supervisor under systemd, as a unit of the user's.

use std::path::{Path, PathBuf};

use super::{Done, Service, call};

const UNIT: &str = "haest-automations.service";

pub(super) fn path(home: &Path) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let config = config.filter(|dir| dir.is_absolute());
    (config.unwrap_or_else(|| home.join(".config"))).join(format!("systemd/user/{UNIT}"))
}

pub(super) fn log(_: &Service) -> String {
    format!(
        "Its log: journalctl --user -u {UNIT}. For rules that run while you are not logged in: loginctl enable-linger"
    )
}

pub(super) fn start(_: &Path) -> Done {
    call("systemctl", &["--user", "daemon-reload"])?;
    call("systemctl", &["--user", "enable", "--now", UNIT])
}

pub(super) fn stop(path: &Path) -> Done {
    if !path.exists() {
        return Ok(());
    }
    call("systemctl", &["--user", "disable", "--now", UNIT])
}

/// `word` as one word of a unit file: `%` starts a specifier there.
fn word(word: &str) -> String {
    let word = word.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", word.replace('%', "%%"))
}

pub(super) fn file(service: &Service) -> String {
    // `$` stands for a variable in a command, not in `Environment`.
    let command = service.command.iter().map(|w| word(w).replace('$', "$$"));
    let command: Vec<_> = command.collect();
    let env = (service.env.iter())
        .map(|(name, value)| format!("Environment={}\n", word(&format!("{name}={value}"))));
    format!(
        "[Unit]\nDescription=haest automations\n\n[Service]\nExecStart={}\nWorkingDirectory={}\n{}Restart=always\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n",
        command.join(" "),
        service.home.replace('%', "%%"),
        env.collect::<String>(),
    )
}
