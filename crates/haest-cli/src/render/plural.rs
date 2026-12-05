//! How many of a thing, in words, as the lines haest says count them: the
//! TUI's activity row (`2 jobs`) and what haest stopped as it exits
//! (`Killed 1 background job.`).

/// `1 background job`, `2 background jobs`: `n`, then `noun`, with an `s`
/// for any number but one.
pub(crate) fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One is the noun as it is; none and many take an `s`.
    #[test]
    fn a_count_is_its_number_then_the_noun_plural_unless_one() {
        assert_eq!(count(1, "background job"), "1 background job");
        assert_eq!(count(2, "subagent"), "2 subagents");
        assert_eq!(count(0, "Code program"), "0 Code programs");
    }
}
