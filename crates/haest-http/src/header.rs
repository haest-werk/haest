//! What HTTP takes as a header's name, and how an error shows a refused one.

/// The longest header name the `http` crate takes, in bytes (its
/// `MAX_HEADER_NAME_LEN`).
const MAX_NAME_LEN: usize = 65_535;

/// Whether `name` can go out as a header's name: 1 to 65,535 of RFC 9110's
/// token characters, letters, digits and ``!#$%&'*+-.^_`|~``, which is what
/// the `http` crate (and so reqwest) takes. An empty name, a longer one, a
/// space, a `:` or a character past ASCII cannot.
pub fn is_header_name(name: &str) -> bool {
    let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    (1..=MAX_NAME_LEN).contains(&name.len()) && name.bytes().all(token)
}

/// A header name as an error that refuses it shows it: up to its first
/// `:`. A name HTTP cannot carry may be a whole pasted header line
/// (`Authorization: Bearer sk-...`), and what follows the `:` is then a
/// secret.
pub fn shown_header_name(name: &str) -> &str {
    name.split_once(':').map_or(name, |(name, _)| name)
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

    /// A pasted header line shows as its name; a name with no `:` shows whole.
    #[test]
    fn a_refused_name_shows_up_to_its_first_colon() {
        assert_eq!(
            shown_header_name("Authorization: Bearer sk-1"),
            "Authorization"
        );
        assert_eq!(shown_header_name("x:a:b"), "x");
        assert_eq!(shown_header_name("x(a)"), "x(a)");
        assert_eq!(shown_header_name(": v"), "");
    }

    /// The `http` crate takes a name of at most 65,535 bytes.
    #[test]
    fn a_header_name_past_65535_bytes_is_refused() {
        assert!(is_header_name(&"a".repeat(65_535)));
        assert!(!is_header_name(&"a".repeat(65_536)));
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
        for len in [65_535, 65_536] {
            let name = "a".repeat(len);
            let theirs = http::HeaderName::from_bytes(name.as_bytes()).is_ok();
            assert_eq!(is_header_name(&name), theirs, "{len} bytes");
        }
    }
}
