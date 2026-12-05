//! What HTTP takes as a header's name.

/// Whether `name` can go out as a header's name: one or more of RFC 9110's
/// token characters, letters, digits and ``!#$%&'*+-.^_`|~``, which is what
/// the `http` crate (and so reqwest) takes. An empty name, a space, a `:` or
/// a character past ASCII cannot.
pub fn is_header_name(name: &str) -> bool {
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    !name.is_empty() && name.bytes().all(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_name_is_one_or_more_token_characters() {
        for name in ["x-opencode-session", "X-Session", "a", "x_1.2~!#$%&'*+^`|"] {
            assert!(is_header_name(name), "{name:?}");
        }
        for name in [
            "",
            "x session",
            "x:a",
            "x(a)",
            "x/a",
            "x\"a",
            "x\ta",
            "x\n",
            "é",
        ] {
            assert!(!is_header_name(name), "{name:?}");
        }
    }

    /// The names the `http` crate takes, and so reqwest: what a check here
    /// lets through never fails the send.
    #[cfg(feature = "http")]
    #[test]
    fn a_header_name_is_what_the_http_crate_takes() {
        for b in 0..=u8::MAX {
            let name = [b'x', b];
            let ours = std::str::from_utf8(&name).is_ok_and(is_header_name);
            let theirs = http::HeaderName::from_bytes(&name).is_ok();
            assert_eq!(ours, theirs, "{b:#04x}");
        }
    }
}
