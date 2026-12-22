//! The supervisor's socket, `<control_dir>/automations.sock`: one line of
//! JSON asks, one answers. It can approve nothing: that is the human's, at a
//! terminal.

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, ErrorKind, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

use haest::{automations::Status, core::error::report};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How long the supervisor may take to answer, and a program to ask it.
pub(super) const WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub(super) enum Ask {
    /// Look at the files now.
    Look,
    Run {
        name: String,
        inputs: Map<String, Value>,
    },
    Rerun {
        name: String,
        all: bool,
    },
    Cancel {
        name: String,
    },
    Pause {
        name: String,
    },
    Resume {
        name: String,
    },
    Dispatch {
        kind: String,
        payload: Value,
    },
}

/// What came of it, and where every armed rule stands after it.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Answer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub rules: BTreeMap<String, Status>,
}

pub(super) fn socket(control: &Path) -> PathBuf {
    control.join("automations.sock")
}

/// The supervisor's answer; None when none runs.
pub(super) fn ask(control: &Path, ask: &Ask) -> Result<Option<Answer>, String> {
    let path = socket(control);
    let stream = match UnixStream::connect(&path) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return Ok(None);
        }
        stream => stream.map_err(|e| format!("{}: {e}", path.display()))?,
    };
    let answer = || -> Result<Answer, Box<dyn std::error::Error>> {
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        writeln!(&stream, "{}", serde_json::to_string(ask)?)?;
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    answer()
        .map(Some)
        .map_err(|e| format!("the supervisor did not answer: {}", report(&*e)))
}
