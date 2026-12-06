//! Which hosts count as OpenAI's, and the stand-in ids.

use super::*;

#[test]
fn only_openai_hosts_count_as_openais_api() {
    for ours in [
        None,
        Some("https://api.openai.com/v1"),
        Some("https://eu.api.openai.com/v1/"),
        Some("https://API.OpenAI.com:443/v1?x=1"),
    ] {
        assert!(is_openai_api(ours), "{ours:?}");
    }
    for theirs in [
        "https://openrouter.ai/api/v1",
        "http://localhost:1234/v1",
        "https://api.openai.com.evil.example/v1",
        "https://evil.example/api.openai.com/v1",
        "https://api.openai.com@evil.example/v1",
    ] {
        assert!(!is_openai_api(Some(theirs)), "{theirs}");
    }
}

#[test]
fn a_host_is_its_domain_or_under_it() {
    for ours in [
        "https://opencode.ai",
        "https://opencode.ai/inference/go/openai/v1",
        "https://api.opencode.ai/v1",
        "https://OPENCODE.AI:443/v1?x=1",
        "https://opencode.ai./v1",
        "https://user:pass@opencode.ai/v1",
    ] {
        assert!(host_is(ours, "opencode.ai"), "{ours}");
    }
    for theirs in [
        "https://notopencode.ai/v1",
        "https://opencode.ai.evil.example/v1",
        "https://evil.example/opencode.ai/v1",
        "https://opencode.ai@evil.example/v1",
        "http://localhost:1234/v1",
    ] {
        assert!(!host_is(theirs, "opencode.ai"), "{theirs}");
    }
}

#[test]
fn random_hex_has_the_asked_length_and_alphabet() {
    let id = random_hex(8);
    assert_eq!(id.len(), 8);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
}
