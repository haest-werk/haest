//! A request lowered to the output cap the key affords: OpenRouter refuses a
//! call whose output cap its key's credit cannot pay for with a 402 whose
//! message says "... but can only afford N." Only the message's words carry
//! N, so anything but that phrase and a plain number reads as no amount
//! (fail closed: the refusal stands).

use haest_http::Request;
use serde_json::Value;

/// The phrase before the amount, the one part of OpenRouter's wording this
/// reads (seen 2026-12-06: "You requested up to 65536 tokens, but can only
/// afford 39904.").
const PHRASE: &str = "can only afford";

/// The output tokens `message` says the key can only afford, floored; None
/// when it says no amount: no phrase, no number after it, a number with a
/// thousands separator or a unit glued on, or one past `u32`.
pub(super) fn affordable(message: &str) -> Option<u32> {
    let (_, after) = message.split_once(PHRASE)?;
    let after = after.trim_start();
    let end = after
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(after.len());
    // A full stop or a comma ends the clause; any other is part of the number.
    let number = after[..end]
        .strip_suffix(['.', ','])
        .unwrap_or(&after[..end]);
    let rest = &after[number.len()..];
    if rest.starts_with(|c: char| c.is_alphanumeric()) {
        return None;
    }
    let whole = match number.split_once('.') {
        Some((whole, frac)) if !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) => {
            whole
        }
        Some(_) => return None,
        None => number,
    };
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Digits only: a parse failure is an overflow, which is no amount.
    whole.parse().ok()
}

/// Why a refused request is not sent again lowered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kept {
    /// Nothing to lower: the refusal stands as the API said it.
    Nothing,
    /// `to` is not above the request's thinking budget
    /// (`thinking.budget_tokens`, which the Messages API wants below
    /// `max_tokens`): the lowered request would be refused for its shape, a
    /// 400 hiding the 402. The refusal stands, and says so.
    Budget { to: u32, budget: u64 },
}

/// `req` with its JSON body's `field` lowered to `to`, and the cap it had.
/// [`Kept::Nothing`] when there is nothing to lower: the body is not a JSON
/// object whose `field` is a whole number that fits a `u32` (a request that
/// set no cap is not given one), or `to` is 0 or not below that cap.
pub(super) fn clamped(req: &Request, field: &str, to: u32) -> Result<(Request, u32), Kept> {
    // A body that is no JSON has no cap to read: nothing to lower.
    let parsed = serde_json::from_slice::<Value>(&req.body).ok();
    let mut body = parsed.ok_or(Kept::Nothing)?;
    let map = body.as_object_mut().ok_or(Kept::Nothing)?;
    let from = map.get(field).and_then(Value::as_u64);
    let from = from
        .and_then(|n| u32::try_from(n).ok())
        .ok_or(Kept::Nothing)?;
    if to == 0 || to >= from {
        return Err(Kept::Nothing);
    }
    let budget = map.get("thinking").and_then(|t| t.get("budget_tokens"));
    if let Some(budget) = budget
        .and_then(Value::as_u64)
        .filter(|b| *b >= u64::from(to))
    {
        return Err(Kept::Budget { to, budget });
    }
    map.insert(field.into(), to.into());
    Ok((req.clone().with_json(&body), from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_amount_after_the_phrase_is_read_and_it_is_floored() {
        let said = |n: &str| affordable(&format!("but can only afford {n} To increase"));
        assert_eq!(said("39904."), Some(39904));
        assert_eq!(said("39904"), Some(39904));
        assert_eq!(said("12.9"), Some(12));
        assert_eq!(said("0"), Some(0));
        // A comma ending the clause is punctuation, as a full stop is.
        assert_eq!(said("39904,"), Some(39904));
        assert_eq!(said("12.9,"), Some(12));
        for unread in [
            "1,234",
            "1,234,",
            "1k",
            "lots",
            "",
            "-5",
            "99999999999",
            ".5",
        ] {
            assert_eq!(said(unread), None, "{unread}");
        }
        assert_eq!(affordable("Insufficient credits"), None);
    }

    #[test]
    fn only_a_lower_nonzero_cap_is_sent() {
        let req = |body: &str| Request::post("http://x").with_body(body.to_string());
        let sent = |r: Request| serde_json::from_slice::<Value>(&r.body).unwrap();
        let (r, from) = clamped(&req(r#"{"max_tokens":100}"#), "max_tokens", 40).unwrap();
        assert_eq!((sent(r)["max_tokens"].as_u64(), from), (Some(40), 100));
        let thinking = r#"{"max_tokens":8000,"thinking":{"budget_tokens":7999}}"#;
        for to in [2000, 7999] {
            let kept = clamped(&req(thinking), "max_tokens", to);
            assert_eq!(kept.err(), Some(Kept::Budget { to, budget: 7999 }));
        }
        assert!(
            clamped(
                &req(r#"{"max_tokens":9000,"thinking":{"budget_tokens":7999}}"#),
                "max_tokens",
                8000
            )
            .is_ok()
        );
        for (body, to) in [
            ("{}", 40),
            (r#"{"max_tokens":100}"#, 100),
            (r#"{"max_tokens":100}"#, 0),
            (r#"{"max_tokens":"100"}"#, 40),
            (r#"{"max_tokens":4294967296}"#, 40),
            ("[]", 40),
            ("not json", 40),
        ] {
            assert_eq!(
                clamped(&req(body), "max_tokens", to).err(),
                Some(Kept::Nothing),
                "{body} {to}"
            );
        }
    }
}
