//! The supervisor under launchd, as a LaunchAgent of the user's.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use super::{Done, Service, call};

const LABEL: &str = "dev.haest.automations";

pub(super) fn path(home: &Path) -> PathBuf {
    home.join(format!("Library/LaunchAgents/{LABEL}.plist"))
}

pub(super) fn log(service: &Service) -> String {
    format!("Its log is {}.", service.log)
}

fn domain() -> String {
    #[expect(unsafe_code, reason = "getuid(2), which cannot fail")]
    // SAFETY: it takes nothing and touches no memory.
    let uid = unsafe { libc::getuid() };
    format!("gui/{uid}")
}

pub(super) fn start(path: &Path) -> Done {
    let file = path.display().to_string();
    let start = || call("launchctl", &["bootstrap", &domain(), &file]);
    // launchd is still letting go of the one before it, at times.
    let mut tries = 0;
    loop {
        match start() {
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(300));
            }
            done => return done,
        }
    }
}

pub(super) fn stop(_: &Path) -> Done {
    call("launchctl", &["bootout", &format!("{}/{LABEL}", domain())])
}

fn text(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    format!("<string>{}</string>", text.replace('>', "&gt;"))
}

pub(super) fn file(service: &Service) -> String {
    let command: String = service.command.iter().map(|word| text(word)).collect();
    let env = (service.env.iter()).map(|(name, value)| {
        let name = text(name).replace("string>", "key>");
        format!("    {name}{}\n", text(value))
    });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array>{command}</array>
  <key>EnvironmentVariables</key><dict>
{}  </dict>
  <key>WorkingDirectory</key>{}
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key>{log}
  <key>StandardErrorPath</key>{log}
</dict>
</plist>
"#,
        env.collect::<String>(),
        text(&service.home),
        log = text(&service.log),
    )
}
