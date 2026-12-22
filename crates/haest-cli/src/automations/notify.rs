//! A word to the human, who may be at no terminal of haest's.

use std::{io, process::Stdio};

use haest::core::{error::report, now_ms, session::iso_utc};
use tokio::process::Command;

use crate::{render::inert, say::errln};

/// A line of the supervisor's own log, which is its stderr.
pub(super) fn say(line: &str) {
    errln!("{} {}", iso_utc(now_ms()), inert(line));
}

/// Show `text` on the desktop, and in the log. Whether the desktop took it.
pub(super) async fn show(title: &str, text: &str) -> bool {
    say(&format!("{title}: {text}"));
    let ran = command(title, text)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .status()
        .await;
    let why = match ran {
        Ok(status) if status.success() => return true,
        Ok(status) => io::Error::other(status.to_string()),
        Err(error) => error,
    };
    say(&format!("(not shown on the desktop: {})", report(&why)));
    false
}

/// The text is an argument of its own, never a part of the script.
#[cfg(target_os = "macos")]
fn command(title: &str, text: &str) -> Command {
    const SCRIPT: [&str; 6] = [
        "-e",
        "on run argv",
        "-e",
        "display notification (item 2 of argv) with title (item 1 of argv)",
        "-e",
        "end run",
    ];
    let mut command = Command::new("osascript");
    command.args(SCRIPT).arg("--").args([title, text]);
    command
}

#[cfg(not(target_os = "macos"))]
fn command(title: &str, text: &str) -> Command {
    let mut command = Command::new("notify-send");
    command.args(["--", title, text]);
    command
}
