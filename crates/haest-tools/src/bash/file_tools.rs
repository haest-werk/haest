//! The file tools Bash's description points the model to (Read, Grep,
//! Glob): only the ones offered beside it (T169).

use crate::BuiltinTool;

/// Which of Read, Grep and Glob are offered beside Bash. All three unless
/// the list that holds Bash says otherwise:
/// [`builtin_tools_where`](crate::builtin_tools_where) knows which
/// built-ins it picks; a host that builds Bash itself keeps all three,
/// haest 0.8.0's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileTools {
    read: bool,
    grep: bool,
    glob: bool,
}

impl Default for FileTools {
    fn default() -> Self {
        Self {
            read: true,
            grep: true,
            glob: true,
        }
    }
}

impl FileTools {
    /// The ones `on` picks.
    pub(crate) fn picked(on: impl Fn(BuiltinTool) -> bool) -> Self {
        Self {
            read: on(BuiltinTool::Read),
            grep: on(BuiltinTool::Grep),
            glob: on(BuiltinTool::Glob),
        }
    }

    /// Bash's sentence that points at them, empty with none of them; with
    /// all three, haest 0.8.0's.
    pub(super) fn prefer(self) -> String {
        let what = match (self.read, self.grep || self.glob) {
            (true, true) => "reading and searching",
            (true, false) => "reading",
            (false, true) => "searching",
            (false, false) => return String::new(),
        };
        let named = [
            (self.read, "Read"),
            (self.grep, "Grep"),
            (self.glob, "Glob"),
        ];
        let names: Vec<&str> = (named.into_iter())
            .filter_map(|(on, name)| on.then_some(name))
            .collect();
        format!(" Prefer {} for {what} files.", names.join("/"))
    }
}
