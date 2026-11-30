//! [`LimitSettings`], the `[limits]` setting: how much haest's JavaScript
//! may hold and do.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

use crate::{
    timeouts::write_changed,
    units::{de_memory, memory_text},
};

/// The `[limits]` setting: how much haest's JavaScript may hold and do. A
/// memory value is text with its unit (`"64MiB"`, `"1GiB"`, `"500MB"`), 1MiB
/// at least; a number alone is refused. `code_calls` is a whole number, 1 at
/// least.
///
/// ```toml
/// [limits.javascript]
/// code_memory    = "64MiB"    # a Code tool run's heap
/// code_calls     = 300        # the tool calls one Code tool run may make
/// sandbox_memory = "64MiB"    # the sandbox `js` command's heap
/// mod_memory     = "128MiB"   # each mod file's heap, for as long as it is loaded
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LimitSettings {
    /// haest's JavaScript: the Code tool, the sandbox `js` command, mod
    /// files.
    pub javascript: JsLimits,
}

/// `[limits.javascript]`: each JavaScript engine's heap, in bytes (an
/// allocation past it is an out-of-memory error inside the script), and the
/// tool calls a Code tool run may make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JsLimits {
    /// A Code tool run's heap. Default 64 MiB.
    #[serde(deserialize_with = "de_memory")]
    pub code_memory: usize,
    /// The tool calls one Code tool run may make; a call past it throws in
    /// the program. Default 300.
    #[serde(deserialize_with = "de_calls")]
    pub code_calls: usize,
    /// The sandbox `js` command's heap. Default 64 MiB.
    #[serde(deserialize_with = "de_memory")]
    pub sandbox_memory: usize,
    /// Each mod file's heap, for as long as it is loaded. Default 128 MiB.
    #[serde(deserialize_with = "de_memory")]
    pub mod_memory: usize,
}

impl Default for JsLimits {
    fn default() -> Self {
        Self {
            code_memory: 64 << 20,
            code_calls: 300,
            sandbox_memory: 64 << 20,
            mod_memory: 128 << 20,
        }
    }
}

/// `javascript` when it is off its default.
impl Serialize for LimitSettings {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let d = Self::default();
        write_changed(
            s,
            &[],
            Some(("javascript", &self.javascript, &d.javascript)),
        )
    }
}

/// A whole number of calls, 1 at least.
fn de_calls<'de, D: Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    match usize::deserialize(d)? {
        0 => Err(D::Error::custom(
            "code_calls is 1 at least: a Code run that may call no tool does nothing",
        )),
        n => Ok(n),
    }
}

/// Every key off its default: a memory as its unit string, `code_calls` as
/// its number.
impl Serialize for JsLimits {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let d = Self::default();
        let m = memory_text;
        write_changed(
            s,
            &[
                ("code_memory", m(self.code_memory), m(d.code_memory)),
                (
                    "sandbox_memory",
                    m(self.sandbox_memory),
                    m(d.sandbox_memory),
                ),
                ("mod_memory", m(self.mod_memory), m(d.mod_memory)),
            ],
            Some(("code_calls", &self.code_calls, &d.code_calls)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(text: &str) -> Result<LimitSettings, String> {
        toml::from_str(text).map_err(|e| e.message().to_string())
    }

    #[test]
    fn an_empty_table_is_every_default_and_writes_nothing() {
        assert_eq!(limits("").unwrap(), LimitSettings::default());
        let written = toml::to_string(&LimitSettings::default()).unwrap();
        assert_eq!(written.trim(), "");
    }

    #[test]
    fn a_table_sets_only_what_it_names_and_writes_back_only_that() {
        let l = limits("[javascript]\nmod_memory = \"1GiB\"").unwrap();
        assert_eq!(l.javascript.mod_memory, 1 << 30);
        assert_eq!(l.javascript.code_memory, 64 << 20);
        let written = toml::to_string(&l).unwrap();
        assert_eq!(limits(&written).unwrap(), l, "{written}");
        assert!(!written.contains("code_memory"), "{written}");
        let l = limits("[javascript]\ncode_calls = 250").unwrap();
        assert_eq!(l.javascript.code_calls, 250);
        let written = toml::to_string(&l).unwrap();
        assert_eq!(limits(&written).unwrap(), l, "{written}");
    }

    #[test]
    fn a_typo_or_a_bare_number_is_refused() {
        let why = limits("[javascript]\ncode_memory = \"512KiB\"").unwrap_err();
        assert!(why.contains("1MiB at least"), "{why}");
        let why = limits("[javascript]\nmemory = \"64MiB\"").unwrap_err();
        assert!(why.contains("memory"), "{why}");
        for bad in ["0", "1.5", "-3", "\"100\""] {
            let text = format!("[javascript]\ncode_calls = {bad}");
            assert!(limits(&text).is_err(), "{bad}");
        }
    }
}
