//! How many of a thing, in words, as every text haest says counts them: a
//! cap's stop and nudge (`it made 1 model call`), a tool's result
//! (`Created a.txt (1 byte)`), the `haest` command's lines (`Killed 1
//! background job.`).

use std::fmt::Display;

/// `1 model call`, `2 model calls`: `n`, a space, then `noun`, with an `s`
/// for any number but one. `noun` is the singular, and one whose plural is
/// not a plain `s` ("directory") does not go through here.
pub fn counted<N: Display + PartialEq + From<u8> + Copy>(n: N, noun: &str) -> String {
    format!("{n} {}", noun_for(n, noun))
}

/// [`counted`]'s noun alone, for a count drawn apart from it (the number
/// in bold, or shortened to `1.2k`): `noun` for one, else with an `s`.
pub fn noun_for<N: PartialEq + From<u8> + Copy>(n: N, noun: &str) -> String {
    let s = if n == N::from(1) { "" } else { "s" };
    format!("{noun}{s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One is the noun as it is; none, many and a part of one take an
    /// `s`, whichever number type counts them.
    #[test]
    fn a_count_is_its_number_then_the_noun_plural_unless_one() {
        assert_eq!(counted(1_u64, "model call"), "1 model call");
        assert_eq!(counted(1_usize, "background job"), "1 background job");
        assert_eq!(counted(1.0, "token"), "1 token");
        assert_eq!(counted(2_usize, "subagent"), "2 subagents");
        assert_eq!(counted(0_u32, "Code program"), "0 Code programs");
        assert_eq!(counted(0.5, "token"), "0.5 tokens");
        assert_eq!(noun_for(1_u64, "char"), "char");
        assert_eq!(noun_for(1200_u64, "char"), "chars");
    }
}
