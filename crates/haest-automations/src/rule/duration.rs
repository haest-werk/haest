//! Lengths and points of time as a rule writes them.

use std::time::Duration;

/// `ms` is before `m`, which it starts with.
const UNITS: [(&str, u64); 5] = [
    ("d", 86_400_000),
    ("h", 3_600_000),
    ("ms", 1),
    ("m", 60_000),
    ("s", 1000),
];

/// The longest one: ten years.
const MOST: u64 = 3650 * 86_400_000;

/// `90s`, `1h30m`, `500ms`, `7d`: whole numbers, each with its unit.
pub(super) fn duration(text: &str) -> Option<Duration> {
    let (mut rest, mut total) = (text.trim(), 0u64);
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let n: u64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        let (unit, ms) = UNITS.iter().find(|(unit, _)| rest.starts_with(unit))?;
        rest = &rest[unit.len()..];
        total = total.checked_add(n.checked_mul(*ms)?)?;
    }
    (1..=MOST)
        .contains(&total)
        .then(|| Duration::from_millis(total))
}

/// `2026-12-24T09:00:00+01:00`, or without the offset, read on `zone`'s
/// clock: in ms since the epoch.
pub(super) fn point(text: &str, zone: crate::Zone) -> Option<u64> {
    let text = text.trim();
    let ms = match chrono::DateTime::parse_from_rfc3339(text) {
        Ok(at) => at.timestamp_millis(),
        Err(_) => ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
            .iter()
            .find_map(|form| chrono::NaiveDateTime::parse_from_str(text, form).ok())
            .and_then(|wall| zone.point(wall))?,
    };
    ms.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Zone;

    #[test]
    fn lengths_have_units() {
        let ms = |text| duration(text).map(|d| d.as_millis());
        assert_eq!(ms("90s"), Some(90_000));
        assert_eq!(ms("1h30m"), Some(5_400_000));
        assert_eq!(ms("500ms"), Some(500));
        assert_eq!(ms("1m500ms"), Some(60_500));
        assert_eq!(ms("7d"), Some(604_800_000));
        for wrong in [
            "",
            "5",
            "0s",
            "m",
            "1.5h",
            "-1s",
            "5 m",
            "1y",
            "99999999999999999999s",
        ] {
            assert_eq!(ms(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_time_without_an_offset_is_on_the_zones_clock() {
        let two_ahead = Zone::fixed(7200).unwrap();
        let nine = Some(1_798_095_600_000);
        assert_eq!(point("2026-12-24T09:00:00+02:00", Zone::utc()), nine);
        assert_eq!(point("2026-12-24T09:00", two_ahead), nine);
        assert_eq!(point("2026-12-24 09:00", two_ahead), nine);
        assert_eq!(point("tomorrow", two_ahead), None);
        assert_eq!(point("1960-01-01T00:00", two_ahead), None);
    }
}
