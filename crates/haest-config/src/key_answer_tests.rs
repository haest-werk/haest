use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Answer, read};
use crate::key_failure::{JsonFault, KeyFailure};

/// 2026-12-03T10:00:00Z.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_796_292_000)
}

fn at(secs: u64) -> Option<SystemTime> {
    Some(UNIX_EPOCH + Duration::from_secs(secs))
}

fn ok(printed: &str) -> Answer {
    read(printed, now()..now()).unwrap_or_else(|e| panic!("{printed}: {e}"))
}

fn refused(printed: &str) -> KeyFailure {
    match read(printed, now()..now()) {
        Ok(a) => panic!("{printed} was read as {:?}", a.key),
        Err(e) => e,
    }
}

/// What is wrong with the JSON `printed`.
fn fault(printed: &str) -> JsonFault {
    match refused(printed) {
        KeyFailure::Json(fault) => fault,
        other => panic!("{printed}: {other:?}"),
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

/// An expiry later than the clock can hold is no expiry: a helper's answer
/// never panics the process that reads it.
#[test]
fn an_expiry_past_what_the_clock_holds_is_none() {
    // {"alg":"none"} . {"exp":1e19} . sig
    let jwt = "eyJhbGciOiJub25lIn0.eyJleHAiOjFlMTl9.c2ln";
    for printed in [
        r#"{"key": "k", "expires_in": 1e300}"#,
        r#"{"key": "k", "expires_at": 1e19}"#,
        jwt,
    ] {
        assert_eq!(ok(printed).expires_at, None, "{printed}");
    }
}

/// A date no calendar has is not a time.
#[test]
fn an_rfc_3339_date_that_does_not_exist_is_refused() {
    for date in ["2027-02-29", "2027-02-31", "2027-04-31", "2100-02-29"] {
        let printed = format!(r#"{{"key": "k", "expires_at": "{date}T00:00:00Z"}}"#);
        assert_eq!(fault(&printed), JsonFault::ExpiresAt, "{date}");
    }
    let leap = ok(r#"{"key": "k", "expires_at": "2028-02-29T00:00:00Z"}"#);
    assert!(leap.expires_at.is_some());
}

/// RFC 3339 is a fixed layout: two digits a field (four for the year),
/// digits after a decimal point, and a zone of `Z` or `+hh:mm`.
#[test]
fn a_time_off_the_rfc_3339_layout_is_refused() {
    for time in [
        "2026-12-03T11:00:00.Z",
        "2099-1-031T11:00:00Z",
        "2026-12-03T1:00:000Z",
        "2026-12-03T11:00:00+7:00",
        "2026-12-03T11:00:00+07:00:00",
        "2026-12-03T11:00:00",
        "+2026-12-03T11:00:00Z",
    ] {
        let printed = format!(r#"{{"key": "k", "expires_at": "{time}"}}"#);
        assert_eq!(fault(&printed), JsonFault::ExpiresAt, "{time}");
    }
}

/// A time before 1970 is a time that has passed: the key expired already.
#[test]
fn an_rfc_3339_time_before_1970_has_expired() {
    let why = refused(r#"{"key": "k", "expires_at": "1969-12-31T23:59:00Z"}"#);
    assert!(matches!(why, KeyFailure::ExpiredAlready(_)), "{why:?}");
}

/// JSON with no key string is refused, and the refusal never carries what
/// was printed (it may be a key).
#[test]
fn json_with_no_key_string_is_refused_without_echoing_it() {
    for (printed, want) in [
        (r#"{"token": "sk-secret"}"#, JsonFault::NoKey),
        (r#"{"key": ""}"#, JsonFault::NotText("key")),
        (r#"{"key": 42}"#, JsonFault::NotText("key")),
    ] {
        let why = refused(printed);
        assert_eq!(why, KeyFailure::Json(want), "{printed}");
        assert!(!why.to_string().contains("sk-secret"), "{why}");
    }
}

#[test]
fn json_haest_cannot_read_is_refused() {
    assert!(matches!(
        fault(r#"{"key": "k", "#),
        JsonFault::Unreadable(_)
    ));
    for (printed, want) in [
        (r#"{"key": "k", "version": 2}"#, JsonFault::Version),
        (
            r#"{"key": "k", "expires_at": "next tuesday"}"#,
            JsonFault::ExpiresAt,
        ),
        (
            r#"{"key": "k", "expires_at": 1796295600, "expires_in": 60}"#,
            JsonFault::BothExpiries,
        ),
        (r#"{"key": "k", "expires_in": -5}"#, JsonFault::ExpiresIn),
        (
            r#"{"key": "k", "renew_command": ""}"#,
            JsonFault::NotText("renew_command"),
        ),
    ] {
        assert_eq!(fault(printed), want, "{printed}");
    }
    assert_eq!(ok(r#"{"key": "k", "version": 1}"#).key, "k");
}

/// A helper that hands back a key already dead would be run again at every
/// ask: it is refused instead.
#[test]
fn a_key_that_expired_already_is_refused() {
    let why = refused(r#"{"key": "k", "expires_at": "2026-12-03T09:59:00Z"}"#);
    assert_eq!(why, KeyFailure::ExpiredAlready(Duration::from_secs(60)));
}

/// A run takes time: `expires_in` counts from its start (the key was made
/// no earlier), and a key is refused when it expired by the run's end.
#[test]
fn expires_in_counts_from_the_runs_start_and_is_checked_at_its_end() {
    let slow = now()..now() + Duration::from_secs(10);
    let answer = read(r#"{"key": "k", "expires_in": 60}"#, slow.clone()).unwrap();
    assert_eq!(answer.expires_at, Some(now() + Duration::from_secs(60)));
    let why = read(r#"{"key": "k", "expires_in": 4}"#, slow).err();
    assert_eq!(
        why,
        Some(KeyFailure::ExpiredAlready(Duration::from_secs(6)))
    );
}

#[test]
fn nothing_printed_is_refused() {
    assert_eq!(refused(" \n"), KeyFailure::Empty);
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
