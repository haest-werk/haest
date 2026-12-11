//! A base URL a URL parser misreads (a password with an unescaped `/`, no
//! host), refused when the provider is resolved, and where it was set.

use haest_core::KeySource;
use serde_json::json;

use super::{
    error::Refused,
    tests::{AskedKeys, entries, keys, registry},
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
            ("MISTRAL_API_KEY", "k"),
            ("MISTRAL_BASE_URL", url),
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
        ("MISTRAL_API_KEY", "k"),
        ("MISTRAL_BASE_URL", misread),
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
        ("mistral", SetBy::Var("MISTRAL_BASE_URL")),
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

/// A custom entry's base URL is checked before its key is read, as its
/// headers are: an entry whose `baseURL` cannot be used asks the host's key
/// source nothing, so a key command (haest-config's `Keys` runs one per
/// `apiKeyEnv`) never runs for a provider that cannot be used.
#[test]
fn a_custom_base_url_that_cannot_be_used_fails_before_the_key_is_asked_for() {
    let misread = "http://user:1234/s3cret@gw.example/v1";
    let custom = entries(json!({
        "json": {"baseURL": misread, "apiKeyEnv": "GW_KEY"},
        "fine": {"baseURL": "http://gw/v1", "apiKeyEnv": "GW_KEY"},
    }))
    .with_entry(
        "rust",
        CustomProviderConfig::anthropic("https:///v1").with_api_key_env("GW_KEY"),
    );
    let keys = AskedKeys::default();
    let reg = registry(keys.clone(), custom);
    for (name, from) in [
        ("json", SetBy::File("baseURL")),
        ("rust", SetBy::Host("base_url")),
    ] {
        let e = reg.resolve(&format!("{name}:m")).expect_err(name);
        let ModelError::Unavailable { source, .. } = &e else {
            panic!("{name}: {e:?}");
        };
        let refused = source.downcast_ref::<Refused<haest_http::EndpointUrlError>>();
        assert_eq!(refused.map(|r| r.from), Some(from), "{name}");
        assert_eq!(keys.take(), Vec::<String>::new(), "{name}");
    }
    // The recorder records: a usable entry asks for its key.
    assert!(reg.resolve("fine:m").is_ok());
    assert!(keys.take().contains(&"GW_KEY".to_owned()));
}

/// Every `*_BASE_URL` answered `url`, every other name as [`AskedKeys`]
/// answers it, each name asked recorded there.
#[derive(Clone)]
struct BaseUrlKeys(&'static str, AskedKeys);

impl KeySource for BaseUrlKeys {
    fn key(&self, name: &str) -> Option<String> {
        let key = self.1.key(name);
        if name.ends_with("_BASE_URL") {
            Some(self.0.into())
        } else if matches!(name, "ANTHROPIC_AUTH_TOKEN" | "CLAUDE_CODE_OAUTH_TOKEN") {
            None
        } else {
            key
        }
    }

    fn why_none(&self, name: &str) -> Option<String> {
        self.1.why_none(name)
    }
}

/// A built-in's base URL is read and checked before its key, as a custom
/// entry's is: a variable that cannot be used (`ANTHROPIC_BASE_URL`) asks
/// the host's key source for no key, so `ANTHROPIC_API_KEY_COMMAND` never
/// runs for a provider that then fails.
#[test]
fn a_builtin_base_url_that_cannot_be_used_fails_before_the_key_is_asked_for() {
    let keys = BaseUrlKeys(
        "http://user:1234/s3cret@gw.example/v1",
        AskedKeys::default(),
    );
    let reg = registry(keys.clone(), entries(json!({})));
    for name in BUILTIN {
        let e = reg.resolve(&format!("{name}:m")).expect_err(name);
        let ModelError::Unavailable { source, .. } = &e else {
            panic!("{name}: {e:?}");
        };
        assert!(
            source.is::<Refused<haest_http::EndpointUrlError>>(),
            "{name}: {e:?}"
        );
        let asked = keys.1.take();
        assert!(
            asked.iter().all(|n| n.ends_with("_BASE_URL")),
            "{name}: {asked:?}"
        );
    }
    // The recorder records: a usable base URL goes on to the key.
    let keys = BaseUrlKeys("http://gw/v1", AskedKeys::default());
    let reg = registry(keys.clone(), entries(json!({})));
    assert!(reg.resolve("anthropic:m").is_ok());
    let asked = keys.1.take();
    assert!(asked.contains(&"ANTHROPIC_API_KEY".to_owned()), "{asked:?}");
}
