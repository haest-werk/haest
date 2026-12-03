use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Answer, read};

const VAR: &str = "ANTHROPIC_API_KEY_COMMAND";

/// 2026-12-03T10:00:00Z.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_796_292_000)
}

fn at(secs: u64) -> Option<SystemTime> {
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

fn ok(printed: &str) -> Answer {
    read(VAR, printed, now()).unwrap_or_else(|e| panic!("{printed}: {e}"))
}

fn refused(printed: &str) -> String {
    match read(VAR, printed, now()) {
        Ok(a) => panic!("{printed} was read as {:?}", a.key),
        Err(e) => e,
    }
}

#[test]
fn a_plain_answer_is_the_key_trimmed_with_no_expiry() {
    let a = ok("  sk-ant-plain\n");
    assert_eq!(
        (a.key.as_str(), a.expires_at, a.renew),
        ("sk-ant-plain", None, None)
    );
}

#[test]
fn a_json_answer_gives_the_key_its_expiry_and_its_renew_command() {
    let a = ok(r#"{"key": "sk-json", "expires_at": 1796295600, "renew_command": "vault renew"}"#);
    assert_eq!(a.key, "sk-json");
    assert_eq!(a.expires_at, at(1_796_295_600));
    assert_eq!(a.renew.as_deref(), Some("vault renew"));
    // No renew_command: the original command runs again (the caller's default).
    assert_eq!(ok(r#"{"key": "k", "expires_at": 1796295600}"#).renew, None);
}

/// AWS's and Kubernetes' helpers print an RFC 3339 time; OAuth answers in
/// seconds from now. Each reads to the same instant.
#[test]
fn an_expiry_is_unix_seconds_rfc_3339_or_seconds_from_now() {
    let want = at(1_796_295_600);
    for printed in [
        r#"{"key": "k", "expires_at": 1796295600}"#,
        r#"{"key": "k", "expires_at": "2026-12-03T11:00:00Z"}"#,
        r#"{"key": "k", "expires_at": "2026-12-03T18:00:00+07:00"}"#,
        r#"{"key": "k", "expires_at": "2026-12-03t11:00:00.250z"}"#,
        r#"{"key": "k", "expires_in": 3600}"#,
    ] {
        let got = ok(printed)
            .expires_at
            .map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs());
        let want = want.map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs());
        assert_eq!(got, want, "{printed}");
    }
}

#[test]
fn json_with_no_key_string_is_refused_without_echoing_it() {
    for printed in [
        r#"{"token": "sk-secret"}"#,
        r#"{"key": ""}"#,
        r#"{"key": 42}"#,
    ] {
        let why = refused(printed);
        assert!(why.contains(VAR) && why.contains("key"), "{why}");
        assert!(!why.contains("sk-secret"), "{why}");
    }
}

#[test]
fn json_haest_cannot_read_is_refused_naming_the_variable() {
    for printed in [
        r#"{"key": "k", "#,
        r#"{"key": "k", "version": 2}"#,
        r#"{"key": "k", "expires_at": "next tuesday"}"#,
        r#"{"key": "k", "expires_at": 1796295600, "expires_in": 60}"#,
        r#"{"key": "k", "renew_command": ""}"#,
    ] {
        let why = refused(printed);
        assert!(why.contains(VAR), "{printed}: {why}");
    }
    assert_eq!(ok(r#"{"key": "k", "version": 1}"#).key, "k");
}

/// A helper that hands back a key already dead would be run again at every
/// ask: it is refused instead.
#[test]
fn a_key_that_expired_already_is_refused() {
    let why = refused(r#"{"key": "k", "expires_at": "2026-12-03T09:59:00Z"}"#);
    assert!(why.contains(VAR) && why.contains("expired"), "{why}");
}

/// A JWT says when it expires (`exp`): no JSON needed around it.
#[test]
fn a_plain_jwt_gives_its_own_expiry() {
    // {"alg":"none","typ":"JWT"} . {"sub":"haest","exp":1796295600} . sig
    let jwt =
        "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiJoYWVzdCIsImV4cCI6MTc5NjI5NTYwMH0.c2ln";
    let a = ok(jwt);
    assert_eq!((a.key.as_str(), a.expires_at), (jwt, at(1_796_295_600)));
}

/// A key with dots that is not a JWT is just a key.
#[test]
fn a_dotted_key_that_is_no_jwt_is_plain() {
    for printed in [
        "sk.or.v1",
        "abc.def.ghi",
        "eyJub3QiOiJqd3QifQ.eyJleHAiOiJzb29uIn0.x",
    ] {
        assert_eq!(ok(printed).expires_at, None, "{printed}");
    }
}
