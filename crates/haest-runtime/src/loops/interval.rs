//! `/loop`'s input, read as Claude Code's `/loop` reads it: `[interval]
//! <prompt>`, the interval a leading `5m` or a trailing `every 5 minutes`.

/// A minute, in milliseconds: the shortest interval (seconds round up to
/// whole minutes, as Claude Code's cron does).
const MINUTE_MS: u64 = 60_000;

/// `/loop`'s input: the prompt, and the interval in ms when one was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Parsed {
    pub(super) every: Option<u64>,
    pub(super) prompt: String,
}

/// Why `/loop`'s input is no loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Refused {
    /// An interval and nothing to run.
    NoPrompt,
    /// An interval of 0, or past a loop's life.
    OutOfRange(String),
}

/// Read `input`, in priority order: (1) a first word of digits and one of
/// `s m h d` is the interval; (2) else a trailing `every <N><unit>` or
/// `every <N> <unit word>` is (`check every PR` has none); (3) else there
/// is no interval and the loop is self-paced.
pub(super) fn parse(input: &str) -> Result<Parsed, Refused> {
    let input = input.trim();
    let (every, prompt) = match leading(input).or_else(|| trailing(input)) {
        Some((ms, prompt)) => (Some(ms?), prompt),
        None => (None, input.to_string()),
    };
    if prompt.trim().is_empty() {
        return Err(Refused::NoPrompt);
    }
    Ok(Parsed {
        every,
        prompt: prompt.trim().to_string(),
    })
}

type Found = Option<(Result<u64, Refused>, String)>;

/// Rule 1: `5m check the deploy`.
fn leading(input: &str) -> Found {
    let (first, rest) = input.split_once(char::is_whitespace).unwrap_or((input, ""));
    let unit = first.chars().last()?;
    let n = first.strip_suffix(unit)?;
    let ms = span(n, &unit.to_string())?;
    Some((ms, rest.to_string()))
}

/// Rule 2: `check the deploy every 20m`, `run tests every 5 minutes`.
fn trailing(input: &str) -> Found {
    let words: Vec<&str> = input.split_whitespace().collect();
    let (ms, used) = match words.as_slice() {
        [.., every, n, unit] if every.eq_ignore_ascii_case("every") => (span(n, unit)?, 3),
        [.., every, nu] if every.eq_ignore_ascii_case("every") => {
            let unit = nu.trim_start_matches(|c: char| c.is_ascii_digit());
            (span(nu.strip_suffix(unit)?, unit)?, 2)
        }
        _ => return None,
    };
    let prompt = words[..words.len() - used].join(" ");
    Some((ms, prompt))
}

/// `n` of `unit` in ms, rounded up to whole minutes; None when it is no
/// time at all (`every PR`), an error when it is a time out of range.
fn span(n: &str, unit: &str) -> Option<Result<u64, Refused>> {
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let unit_ms: u64 = match unit.to_ascii_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1_000,
        "m" | "min" | "mins" | "minute" | "minutes" => MINUTE_MS,
        "h" | "hr" | "hrs" | "hour" | "hours" => 60 * MINUTE_MS,
        "d" | "day" | "days" => 24 * 60 * MINUTE_MS,
        _ => return None,
    };
    let given = format!("{n}{unit}");
    let ms = n
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(unit_ms))
        .map(|ms| ms.div_ceil(MINUTE_MS) * MINUTE_MS)
        .filter(|ms| (MINUTE_MS..=super::LOOP_LIFE_MS).contains(ms));
    Some(ms.ok_or(Refused::OutOfRange(given)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every(input: &str) -> (Option<u64>, String) {
        let p = parse(input).unwrap();
        (p.every, p.prompt)
    }

    /// Claude Code's examples, each by the rule it names.
    #[test]
    fn an_interval_leads_or_trails_and_every_pr_is_none() {
        let min = 60_000;
        assert_eq!(
            every("5m /babysit-prs"),
            (Some(5 * min), "/babysit-prs".into())
        );
        assert_eq!(
            every("check the deploy every 20m"),
            (Some(20 * min), "check the deploy".into())
        );
        assert_eq!(
            every("run tests every 5 minutes"),
            (Some(5 * min), "run tests".into())
        );
        assert_eq!(every("check the deploy"), (None, "check the deploy".into()));
        assert_eq!(every("check every PR"), (None, "check every PR".into()));
        assert_eq!(every("2h report"), (Some(120 * min), "report".into()));
        assert_eq!(every("1d tidy"), (Some(24 * 60 * min), "tidy".into()));
    }

    #[test]
    fn seconds_round_up_to_a_minute() {
        assert_eq!(every("30s ping").0, Some(60_000));
        assert_eq!(every("90s ping").0, Some(120_000));
    }

    #[test]
    fn an_interval_alone_or_out_of_range_is_refused() {
        assert_eq!(parse("5m"), Err(Refused::NoPrompt));
        assert_eq!(parse(""), Err(Refused::NoPrompt));
        assert!(matches!(parse("0m ping"), Err(Refused::OutOfRange(_))));
        assert!(matches!(parse("31d ping"), Err(Refused::OutOfRange(_))));
    }
}
