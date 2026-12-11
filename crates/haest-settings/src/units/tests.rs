use std::time::Duration;

use super::*;

#[test]
fn a_duration_reads_in_each_unit_and_writes_back_in_the_largest_whole_one() {
    let secs = Duration::from_secs;
    for (text, want, back) in [
        ("500ms", Duration::from_millis(500), "500ms"),
        ("30s", secs(30), "30s"),
        ("10m", secs(600), "10m"),
        ("1.5h", secs(5_400), "90m"),
        ("90s", secs(90), "90s"),
        ("120s", secs(120), "2m"),
        ("0.25s", Duration::from_millis(250), "250ms"),
        (" 30 s ", secs(30), "30s"),
        ("1.0005ms", Duration::from_nanos(1_000_500), "1.0005ms"),
    ] {
        let d = duration(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(d, want, "{text}");
        assert_eq!(duration_text(d), back, "{text}");
        assert_eq!(duration(back).unwrap(), d, "{back} reads back");
    }
}

#[test]
fn a_duration_needs_its_unit_and_more_than_nothing() {
    for text in [
        "30", "30sec", "30M", "s", ".5s", "5.s", "1e3s", "-5s", "30 m s", "",
    ] {
        let why = duration(text).unwrap_err();
        assert!(why.contains("is no duration"), "{text}: {why}");
    }
    for text in ["0s", "0.0h", "0.0000001ms"] {
        assert!(duration(text).unwrap_err().contains("above 0"), "{text}");
    }
    let why = duration("99999999999999999999999h").unwrap_err();
    assert!(why.contains("too long"), "{why}");
}

#[test]
fn memory_reads_any_case_and_writes_back_binary_or_decimal_whole() {
    for (text, want, back) in [
        ("64MiB", 64 << 20, "64MiB"),
        ("1GiB", 1 << 30, "1GiB"),
        ("128mib", 128 << 20, "128MiB"),
        ("500MB", 500_000_000, "500MB"),
        ("1.5GiB", 3 << 29, "1536MiB"),
        ("2048KiB", 2 << 20, "2MiB"),
        ("1048577B", (1 << 20) + 1, "1048577B"),
    ] {
        let bytes = memory(text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(bytes, want, "{text}");
        assert_eq!(memory_text(bytes), back, "{text}");
        assert_eq!(memory(back).unwrap(), bytes, "{back} reads back");
    }
}

#[test]
fn memory_needs_its_unit_and_a_megabyte() {
    for text in ["64", "64M", "64 megs", "MiB", "-1MiB"] {
        assert!(memory(text).unwrap_err().contains("is no size"), "{text}");
    }
    for text in ["512KiB", "1MB", "0B"] {
        assert!(
            memory(text).unwrap_err().contains("1MiB at least"),
            "{text}"
        );
    }
    assert_eq!(memory("1MiB"), Ok(MIN_MEMORY));
}

#[test]
fn a_bare_number_in_a_file_is_refused_saying_how_to_write_it() {
    #[derive(Debug, serde::Deserialize)]
    struct T {
        #[serde(deserialize_with = "de_duration")]
        t: Duration,
    }
    let read = |text: &str| toml::from_str::<T>(text).map(|t| t.t);
    assert_eq!(read("t = \"30s\"").unwrap(), Duration::from_secs(30));
    let why = read("t = 30").unwrap_err().to_string();
    assert!(
        why.contains("30 has no unit") && why.contains("\"30s\""),
        "{why}"
    );
    let why = read("t = 1.5").unwrap_err().to_string();
    assert!(why.contains("1.5 has no unit"), "{why}");
    let why = read("t = \"30x\"").unwrap_err().to_string();
    assert!(why.contains("\"30x\" is no duration"), "{why}");
}
