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
fn is_header_name(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len()) && name.bytes().all(is_token)
}

/// Whether `value` can go out as a header's value: any text with no
/// control character but tab (no byte 0x00 to 0x1F but 0x09, no 0x7F),
/// which is what the `http` crate (and so reqwest) takes. A line break
/// would end the header, and the rest of the value would be read as one of
/// its own.
fn is_header_value(value: &str) -> bool {
    value.bytes().all(|b| b == b'\t' || !b.is_ascii_control())
}

/// The most of a header name an error or Debug output shows.
const SHOWN_NAME_LEN: usize = 64;

/// A header name as an error or Debug output shows it: its token
/// characters (letters, digits and ``!#$%&'*+-.^_`|~``) up to the first
/// that is not one, and at most 64 of them, then `…` when it was cut
/// (`x(a)` as `x…`); a shorter name with no other character shows whole.
/// A name HTTP cannot carry may be a whole pasted header line
/// (`Authorization: Bearer sk-...`, or with a space, a tab or an `=` for
/// the `:`), and what follows the name is then a secret. What shows holds
/// no control character.
pub fn shown_header_name(name: &str) -> String {
    let tokens = name
        .bytes()
        .position(|b| !is_token(b))
        .unwrap_or(name.len());
    // Every byte before `tokens` is ASCII, so the cut falls on a
    // character's edge.
    match tokens.min(SHOWN_NAME_LEN) {
        end if end == name.len() => name.to_owned(),
        end => format!("{}…", &name[..end]),
    }
}

/// A header HTTP cannot carry: [`check_headers`]' and
/// [`check_header_name`]'s error. Each holds the header's name as
/// [`shown_header_name`] shows it (`x(a)` as `x…`), and never the value: a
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
        Err(HeaderRefused::Name(shown_header_name(name)))
    }
}

/// `name: value` refused when HTTP cannot carry it, its name checked first.
fn check_header(name: &str, value: &str) -> Result<(), HeaderRefused> {
    check_header_name(name)?;
    if is_header_value(value) {
        Ok(())
    } else {
        Err(HeaderRefused::Value(shown_header_name(name)))
    }
}

/// `headers`, each `(name, value)`, refused at the first one HTTP cannot
/// carry, its name checked before its value.
///
/// # Errors
///
/// That header's [`HeaderRefused::Name`] or [`HeaderRefused::Value`].
pub fn check_headers(headers: &[(String, String)]) -> Result<(), HeaderRefused> {
    headers
        .iter()
        .try_for_each(|(name, value)| check_header(name, value))
}

/// A request's `headers` refused, before anything is sent, when HTTP cannot
/// carry one: what `ReqwestClient` and the `http` conversion check, so the
/// error says which header, where reqwest's and http's own say neither.
/// It covers every way a header gets there (a setter cannot fail, a
/// routing key or a hook's `${NAME}` is filled in late).
#[cfg(any(feature = "reqwest", feature = "http"))]
pub(crate) fn check_request_headers(headers: &[(String, String)]) -> Result<(), crate::HttpError> {
    check_headers(headers).map_err(|refused| crate::HttpError::Request(refused.into()))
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

    /// A name shows up to its first character HTTP does not take in one,
    /// and a `…` marks the cut, so a pasted header line shows as its name
    /// (whatever ends it: a `:`, a space, a tab, an `=`) and a name cut
    /// short never reads as one HTTP takes. A name with no such character
    /// shows whole.
    #[test]
    fn a_refused_name_shows_up_to_its_first_character_http_does_not_take() {
        for (name, shown) in [
            ("Authorization: Bearer sk-1", "Authorization…"),
            ("Authorization Bearer sk-1", "Authorization…"),
            ("Authorization\tBearer sk-1", "Authorization…"),
            ("X-Api-Key=sk-1", "X-Api-Key…"),
            ("Authorization:Bearer", "Authorization…"),
            ("x:a:b", "x…"),
            ("x(a)", "x…"),
            ("x\nsk-1", "x…"),
            ("x-é", "x-…"),
            ("é", "…"),
            (": v", "…"),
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
                "x…"
            };
            assert_eq!(shown_header_name(&name), shown, "{c:?}");
        }
    }

    /// A name shows at most its first 64 characters, then `…`: a name of
    /// nothing but token characters past 65,535 bytes is refused, and an
    /// error never holds 64 KiB of it, nor of a long name refused for its
    /// value.
    #[test]
    fn a_shown_name_is_at_most_64_characters() {
        let a = |n: usize| "a".repeat(n);
        let cut = format!("{}…", a(64));
        assert_eq!(shown_header_name(&a(64)), a(64));
        assert_eq!(shown_header_name(&a(65)), cut);
        assert_eq!(shown_header_name(&a(65_536)), cut);
        assert_eq!(shown_header_name(&format!("{}: sk-1", a(100))), cut);
        assert_eq!(
            check_header_name(&a(65_536)),
            Err(HeaderRefused::Name(cut.clone()))
        );
        assert_eq!(
            check_headers(&[(a(100), "\n".into())]),
            Err(HeaderRefused::Value(cut))
        );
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
        for (line, name) in [
            ("Authorization: Bearer sk-SECRET", "Authorization…"),
            ("Authorization Bearer sk-SECRET", "Authorization…"),
            ("Authorization\tBearer sk-SECRET", "Authorization…"),
            ("X-Api-Key=sk-SECRET", "X-Api-Key…"),
        ] {
            let refused = check_header(line, "\n").unwrap_err();
            assert_eq!(refused, HeaderRefused::Name(name.into()));
            for shown in [format!("{refused}"), format!("{refused:?}")] {
                assert!(!shown.contains("SECRET"), "{shown}");
            }
        }
        assert_eq!(
            check_header("x(a)", "v").unwrap_err().to_string(),
            "header \"x…\" has a name HTTP cannot carry"
        );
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
    /// pasted header line as a name, whatever ends its name. No byte of
    /// `SECRET` may show.
    #[cfg(any(feature = "reqwest", feature = "http"))]
    fn unsendable() -> Vec<(crate::Request, HeaderRefused)> {
        let get = || crate::Request::get("http://127.0.0.1:9/");
        let line = |line: &str, name: &str| {
            let refused = HeaderRefused::Name(name.into());
            (get().with_header(line, "v"), refused)
        };
        vec![
            (
                get().with_header("X-Session", "s1\r\nX-Evil: SECRET"),
                HeaderRefused::Value("X-Session".into()),
            ),
            line("Authorization: Bearer SECRET", "Authorization…"),
            line("Authorization Bearer SECRET", "Authorization…"),
            line("Authorization\tBearer SECRET", "Authorization…"),
            line("X-Api-Key=SECRET", "X-Api-Key…"),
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
