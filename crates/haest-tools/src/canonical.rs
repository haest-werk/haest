//! Reading a call's input. [`pick`]: the canonical input shape a host's
//! transcript renders, built from the raw input by renaming keys. A key the
//! call did not send stays absent, never `null`.

use haest_core::tool::JsonMap;

/// Bash's canonical input. Its timeout key is `timeout`; Monitor's is
/// `timeout_ms` (T94 S6), so each tool picks over its own list.
pub(crate) const BASH_CANONICAL: &[(&str, &str)] = &[
    ("command", "command"),
    ("description", "description"),
    ("timeoutMs", "timeout"),
];

/// Monitor's canonical input (its timeout key is `timeout_ms`).
pub(crate) const MONITOR_CANONICAL: &[(&str, &str)] = &[
    ("command", "command"),
    ("description", "description"),
    ("timeoutMs", "timeout_ms"),
];

/// `(canonical key, input key)` pairs; input keys the call did not send are left out.
pub(crate) fn pick(input: &JsonMap, keys: &[(&str, &str)]) -> JsonMap {
    keys.iter()
        .filter_map(|(to, from)| input.get(*from).map(|v| ((*to).to_string(), v.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renames_present_keys_and_leaves_absent_ones_out() {
        let input = json!({"file_path": "a.txt", "offset": 2});
        let out = pick(
            input.as_object().unwrap(),
            &[
                ("path", "file_path"),
                ("offset", "offset"),
                ("limit", "limit"),
            ],
        );
        assert_eq!(json!(out), json!({"path": "a.txt", "offset": 2}));
    }
}
