use super::*;

fn timeouts(text: &str) -> Result<TimeoutSettings, String> {
    toml::from_str(text).map_err(|e| e.message().to_string())
}

#[test]
fn an_empty_table_is_every_default_and_writes_nothing() {
    assert_eq!(timeouts("").unwrap(), TimeoutSettings::default());
    let written = toml::to_string(&TimeoutSettings::default()).unwrap();
    assert_eq!(written.trim(), "");
}

#[test]
fn a_table_sets_only_what_it_names_and_writes_back_only_that() {
    let t = timeouts("hook = \"30s\"\n[javascript]\ncode = \"1.5h\"").unwrap();
    assert_eq!(t.hook, Duration::from_secs(30));
    assert_eq!(t.javascript.code, Duration::from_secs(5_400));
    assert_eq!(t.ask, TimeoutSettings::default().ask);
    assert_eq!(t.javascript.mod_slice, JsTimeouts::default().mod_slice);
    let written = toml::to_string(&t).unwrap();
    assert_eq!(timeouts(&written).unwrap(), t, "{written}");
    assert!(
        !written.contains("ask") && written.contains("\"90m\""),
        "{written}"
    );
    let t = timeouts(
        "bash = \"5m\"\nbash_max = \"1h\"\nmodel_headers = \"90s\"\nmcp_call = \"30m\"\nmcp_connect = \"2m\"\nweb_fetch = \"45s\"\nweb_search = \"20s\"",
    )
    .unwrap();
    let mins = |m: u64| Duration::from_secs(m * 60);
    assert_eq!(
        (t.bash, t.bash_max, t.model_headers, t.mcp_call),
        (mins(5), mins(60), Duration::from_secs(90), mins(30))
    );
    assert_eq!(
        (t.mcp_connect, t.web_fetch, t.web_search),
        (mins(2), Duration::from_secs(45), Duration::from_secs(20))
    );
    assert_eq!(timeouts(&toml::to_string(&t).unwrap()).unwrap(), t);
}

#[test]
fn a_silent_stream_ends_after_five_minutes_unless_set_or_turned_off() {
    let t = timeouts("").unwrap();
    assert_eq!(t.model_stall, Some(Duration::from_secs(300)));
    for (text, want) in [
        ("model_stall = \"90s\"", Some(Duration::from_secs(90))),
        ("model_stall = \"off\"", None),
    ] {
        let stall = timeouts(text).unwrap();
        assert_eq!(stall.model_stall, want, "{text}");
        let written = toml::to_string(&stall).unwrap();
        assert_eq!(timeouts(&written).unwrap(), stall, "{written}");
        assert_ne!(written.trim(), "", "{text} is written back");
    }
    assert!(timeouts("model_stall = 90").is_err());
    assert!(timeouts("model_stall = \"of\"").is_err());
}

#[test]
fn a_background_programs_deadline_is_its_own() {
    assert_eq!(
        JsTimeouts::default().code_background,
        Duration::from_secs(30 * 60)
    );
    let t = timeouts("[javascript]\ncode_background = \"2h\"").unwrap();
    assert_eq!(t.javascript.code_background, Duration::from_secs(7_200));
    assert_eq!(t.javascript.code, JsTimeouts::default().code);
    let written = toml::to_string(&t).unwrap();
    assert!(written.contains("code_background = \"2h\""), "{written}");
    assert_eq!(timeouts(&written).unwrap(), t);
}

#[test]
fn a_typo_or_a_bare_number_is_refused() {
    let why = timeouts("hok = \"30s\"").unwrap_err();
    assert!(why.contains("hok"), "{why}");
    let why = timeouts("[javascript]\ncode = 600").unwrap_err();
    assert!(why.contains("600 has no unit"), "{why}");
}
