//! What HTTP takes as a header's name and value, and the error that refuses
//! one: it names the header, never its value.

/// The longest header name the `http` crate takes, in bytes (its
/// `MAX_HEADER_NAME_LEN`).
const MAX_NAME_LEN: usize = 65_535;

/// Whether `b` is one of RFC 9110's token characters, the ones a header
/// name is made of: letters, digits and ``!#$%&'*+-.^_`|~``.
fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// Whether `name` can go out as a header's name: 1 to 65,535 token
/// characters ([`is_token`]), which is what the `http` crate (and so
/// reqwest) takes. An empty name, a longer one, a space, a `:` or a
/// character past ASCII cannot.
pub(crate) fn is_header_name(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len()) && name.bytes().all(is_token)
}

/// Whether `value` can go out as a header's value: any text with no
/// control character but tab (no byte 0x00 to 0x1F but 0x09, no 0x7F),
/// which is what the `http` crate (and so reqwest) takes. A line break
/// would end the header, and the rest of the value would be read as one of
/// its own.
pub(crate) fn is_header_value(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || !b.is_ascii_control())
}

/// A header name as an error that refuses it shows it: up to its first
/// character HTTP does not take in a name. A name HTTP cannot carry may be
/// a whole pasted header line, with its `:` (`Authorization: Bearer
/// sk-...`) or without (`Authorization Bearer sk-...`), and what follows
/// the name is then a secret.
pub fn shown_header_name(name: &str) -> &str {
    // Every byte before the first that is not a token is ASCII, so the cut
    // falls on a character's edge.
    let end = name
        .bytes()
        .position(|b| !is_token(b))
        .unwrap_or(name.len());
    &name[..end]
}

/// A header HTTP cannot carry: [`check_header`]'s and
/// [`check_header_name`]'s error. Each holds the header's name as
/// [`shown_header_name`] shows it (`x(a)` as `x`), and never the value: a
/// header may carry a key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeaderRefused {
    /// Its name is not 1 to 65,535 of RFC 9110's token characters.
    #[error("header {0:?} has a name HTTP cannot carry")]
    Name(String),
    /// Its value holds a control character other than tab.
    #[error("header {0:?} has a value HTTP cannot carry")]
    Value(String),
}

/// `name` refused when HTTP cannot carry it as a header's name, whatever
/// the value (a session header's is the request's routing key).
///
/// # Errors
///
/// [`HeaderRefused::Name`].
pub fn check_header_name(name: &str) -> Result<(), HeaderRefused> {
    if is_header_name(name) {
        Ok(())
    } else {
        Err(HeaderRefused::Name(shown_header_name(name).to_owned()))
    }
}

/// `name: value` refused when HTTP cannot carry it, its name checked first.
///
/// # Errors
///
/// [`HeaderRefused::Name`] or [`HeaderRefused::Value`].
pub fn check_header(name: &str, value: &str) -> Result<(), HeaderRefused> {
    check_header_name(name)?;
    if is_header_value(value) {
        Ok(())
    } else {
        Err(HeaderRefused::Value(name.to_owned()))
    }
}

/// A request's `headers` refused, before anything is sent, when HTTP cannot
/// carry one: what `ReqwestClient` and the `http` conversion check, so the
/// error says which header, where reqwest's and http's own say neither. It covers every way a header gets there (a
/// setter cannot fail, a routing key or a hook's `${NAME}` is filled in
/// late).
#[cfg(any(feature = "reqwest", feature = "http"))]
pub(crate) fn check_headers(headers: &[(String, String)]) -> Result<(), crate::HttpError> {
    headers
        .iter()
        .try_for_each(|(name, value)| check_header(name, value))
        .map_err(|refused| crate::HttpError::Request(refused.into()))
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

    /// A name shows up to its first character HTTP does not take in one, so
    /// a pasted header line shows as its name, with or without its `:`; a
    /// name HTTP takes shows whole.
    #[test]
    fn a_refused_name_shows_up_to_its_first_character_http_does_not_take() {
        for (name, shown) in [
            ("Authorization: Bearer sk-1", "Authorization"),
            ("Authorization Bearer sk-1", "Authorization"),
            ("Authorization:Bearer", "Authorization"),
            ("x:a:b", "x"),
            ("x(a)", "x"),
            ("x\nsk-1", "x"),
            ("x-é", "x-"),
            ("é", ""),
            (": v", ""),
            ("", ""),
            ("x-key_1.~", "x-key_1.~"),
        ] {
            assert_eq!(shown_header_name(name), shown, "{name:?}");
        }
        // Whatever follows a character a name cannot hold never shows.
        for c in (0..=u8::MAX).map(char::from).chain(['€', '\u{2028}']) {
            let name = format!("x{c}SECRET");
            let shown = if is_header_name(&name) {
                name.as_str()
            } else {
                "x"
            };
            assert_eq!(shown_header_name(&name), shown, "{c:?}");
        }
    }

    /// The `http` crate takes a name of at most 65,535 bytes.
    #[test]
    fn a_header_name_past_65535_bytes_is_refused() {
        assert!(is_header_name(&"a".repeat(65_535)));
        assert!(!is_header_name(&"a".repeat(65_536)));
    }

    /// A value is any text with no control character but tab.
    #[test]
    fn a_header_value_is_text_with_no_control_character_but_tab() {
        for value in ["", "Bearer sk-1", "a\tb", "café", "€", " x "] {
            assert!(is_header_value(value), "{value:?}");
        }
        for value in ["a\nb", "a\r", "\0", "a\u{1b}[2J", "a\u{7f}"] {
            assert!(!is_header_value(value), "{value:?}");
        }
    }

    /// A refused header names itself as an error shows a name, never its
    /// value, and a bad name is said before a bad value.
    #[test]
    fn a_refused_header_is_named_without_its_value() {
        assert_eq!(check_header("X-Key", "sk-1"), Ok(()));
        let refused = check_header("X-Key", "sk-SECRET\n").unwrap_err();
        assert_eq!(refused, HeaderRefused::Value("X-Key".into()));
        for line in [
            "Authorization: Bearer sk-SECRET",
            "Authorization Bearer sk-SECRET",
        ] {
            let refused = check_header(line, "\n").unwrap_err();
            assert_eq!(refused, HeaderRefused::Name("Authorization".into()));
            for shown in [format!("{refused}"), format!("{refused:?}")] {
                assert!(!shown.contains("SECRET"), "{shown}");
            }
        }
        assert_eq!(check_header_name("x-session"), Ok(()));
        assert_eq!(
            check_header_name(""),
            Err(HeaderRefused::Name(String::new()))
        );
    }

    /// The values the `http` crate takes, and so reqwest.
    #[cfg(feature = "http")]
    #[test]
    fn a_header_value_is_what_the_http_crate_takes() {
        for c in (0..=u8::MAX).map(char::from).chain(['€', '\u{2028}']) {
            let value = format!("v{c}");
            let theirs = http::HeaderValue::from_str(&value).is_ok();
            assert_eq!(is_header_value(&value), theirs, "{c:?}");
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
        for len in [65_535, 65_536] {
            let name = "a".repeat(len);
            let theirs = http::HeaderName::from_bytes(name.as_bytes()).is_ok();
            assert_eq!(is_header_name(&name), theirs, "{len} bytes");
        }
    }

    /// Requests with a header HTTP cannot carry, each with what refuses it:
    /// a routing key with a line break as a session header's value, and a
    /// pasted header line as a name, with and without its `:`. No byte of
    /// `SECRET` may show.
    #[cfg(any(feature = "reqwest", feature = "http"))]
    fn unsendable() -> [(crate::Request, HeaderRefused); 3] {
        let get = || crate::Request::get("http://127.0.0.1:9/");
        [
            (
                get().with_header("X-Session", "s1\r\nX-Evil: SECRET"),
                HeaderRefused::Value("X-Session".into()),
            ),
            (
                get().with_header("Authorization: Bearer SECRET", "v"),
                HeaderRefused::Name("Authorization".into()),
            ),
            (
                get().with_header("Authorization Bearer SECRET", "v"),
                HeaderRefused::Name("Authorization".into()),
            ),
        ]
    }

    /// `e` is a request error whose source is `refused`, and neither its
    /// text nor its Debug output shows a secret.
    #[cfg(any(feature = "reqwest", feature = "http"))]
    fn assert_refused(e: &crate::HttpError, refused: &HeaderRefused) {
        use std::error::Error as _;
        assert!(matches!(e, crate::HttpError::Request(_)), "{e:?}");
        let source = e.source().and_then(|s| s.downcast_ref::<HeaderRefused>());
        assert_eq!(source, Some(refused), "{e:?}");
        let shown = format!("{e:?} {e} {refused}");
        assert!(!shown.contains("SECRET"), "{shown}");
    }

    /// The default client refuses such a request before it sends anything
    /// (RS-TEST-2: reqwest's own error named neither the header nor where).
    #[cfg(feature = "reqwest")]
    #[tokio::test]
    async fn the_default_client_names_a_header_it_cannot_send() {
        for (req, refused) in unsendable() {
            let e = crate::ReqwestClient::new().send(req).await.unwrap_err();
            assert_refused(&e, &refused);
        }
    }

    /// So does the conversion into the `http` crate's request.
    #[cfg(feature = "http")]
    #[test]
    fn the_http_conversion_names_a_header_it_cannot_carry() {
        for (req, refused) in unsendable() {
            let e = http::Request::<bytes::Bytes>::try_from(req).unwrap_err();
            assert_refused(&e, &refused);
        }
    }
}
