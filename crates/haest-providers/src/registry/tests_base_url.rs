//! A base URL a URL parser misreads (a password with an unescaped `/`, no
//! host), refused when the provider is resolved, and where it was set.

use serde_json::json;

use super::{
    tests::{entries, keys, registry},
    *,
};

/// A base URL whose password holds an unescaped `/` reads to a URL parser
/// as another host (`user`, port 1234): each built-in's variable, a
/// providers.json entry and an entry written in Rust are refused when the
/// provider is resolved, the reason naming the provider and showing no
/// credential. Percent-encoded, each resolves.
#[test]
fn a_base_url_a_parser_misreads_is_refused_at_resolve() {
    let misread = "http://user:1234/s3cret@gw.example/v1";
    let encoded = "http://user:1234%2Fs3cret@gw.example/v1";
    for url in [misread, encoded] {
        let keys = keys(&[
            ("ANTHROPIC_API_KEY", "k"),
            ("ANTHROPIC_BASE_URL", url),
            ("OPENAI_API_KEY", "k"),
            ("OPENAI_BASE_URL", url),
            ("OPENROUTER_API_KEY", "k"),
            ("OPENROUTER_BASE_URL", url),
            ("PAPERINSTRUMENTS_API_KEY", "k"),
            ("PAPERINSTRUMENTS_BASE_URL", url),
        ]);
        let custom = entries(serde_json::json!({"json": {"baseURL": url}}))
            .with_entry("rust", CustomProviderConfig::anthropic(url));
        let reg = registry(keys, custom);
        for name in BUILTIN.into_iter().chain(["json", "rust"]) {
            let resolved = reg.resolve(&format!("{name}:m"));
            if url == encoded {
                assert!(resolved.is_ok(), "{name}: {:?}", resolved.err());
                continue;
            }
            let Err(e @ ModelError::Unavailable { .. }) = resolved else {
                panic!("{name}: {:?}", resolved.map(|r| r.model().to_string()));
            };
            let said = haest_core::error::report(&e);
            assert!(!said.contains("s3cret") && !said.contains("1234"), "{said}");
            assert!(said.contains(name), "{said}");
        }
    }
}

/// A refused base URL says where it was set, as a refused `broker_url`
/// does: the built-in's variable, the entry's `baseURL` (an entry named
/// like a built-in included), or, for an entry the host built in Rust, the
/// `base_url` it gave (that entry is in no providers.json).
#[test]
fn a_refused_base_url_names_where_it_was_set() {
    let misread = "http://user:1234/s3cret@gw.example/v1";
    let keys = keys(&[
        ("ANTHROPIC_API_KEY", "k"),
        ("ANTHROPIC_BASE_URL", misread),
        ("OPENAI_API_KEY", "k"),
        ("OPENAI_BASE_URL", misread),
        ("OPENROUTER_API_KEY", "k"),
        ("OPENROUTER_BASE_URL", misread),
        ("PAPERINSTRUMENTS_API_KEY", "k"),
        ("PAPERINSTRUMENTS_BASE_URL", "https:///v1"),
    ]);
    let custom = entries(json!({"json": {"baseURL": misread}, "openai": {"baseURL": misread}}))
        .with_entry("rust", CustomProviderConfig::anthropic(misread));
    let reg = registry(keys, custom);
    for (name, from) in [
        ("anthropic", SetBy::Var("ANTHROPIC_BASE_URL")),
        ("openai", SetBy::File("baseURL")),
        ("openrouter", SetBy::Var("OPENROUTER_BASE_URL")),
        ("paperinstruments", SetBy::Var("PAPERINSTRUMENTS_BASE_URL")),
        ("json", SetBy::File("baseURL")),
        ("rust", SetBy::Host("base_url")),
    ] {
        let e = reg.resolve(&format!("{name}:m")).expect_err(name);
        let ModelError::Unavailable { source, .. } = &e else {
            panic!("{name}: {e:?}");
        };
        let refused = source.downcast_ref::<Refused<haest_http::EndpointUrlError>>();
        assert_eq!(refused.map(|r| r.from), Some(from), "{name}");
        haest_core::testing::assert_causes_said_once(&e);
    }
}
