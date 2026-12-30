use super::*;

#[test]
fn grow_defers_claudes_deferred_set_and_toolsearch_sees_compat_specs() {
    let compat = Compat::new(CompatMode::ClaudeCode, Some(&model("sonnet", 5.5))).unwrap();
    let source = compat.wrap_source(
        Tools::from_iter([
            fake("Read", props(&["file_path"])),
            fake("Bash", props(&["command"])),
            fake("Monitor", props(&["command", "description", "timeout_ms"])),
            fake("WebFetch", props(&["url", "prompt"])),
            fake("CronCreate", props(&["cron", "prompt"])),
        ])
        .into(),
    );
    let deferral = compat.deferral(DeferMode::Grow);
    let deferred = DeferredTools::new(source, deferral.clone());
    let tools = compat.wrap_source(deferred.into());
    assert_eq!(names(&tools.tools()), ["Bash", "Read", "ToolSearch"]);
    let search = tools.tools().get("ToolSearch").unwrap().clone();
    let spec = super::super::snapshot()
        .tools
        .iter()
        .find(|spec| spec.name == "ToolSearch")
        .unwrap();
    // Claude's ToolSearch description is static; the deferred names move to
    // the system-role environment message the request shape builds.
    assert_eq!(search.description(), spec.description);
    assert!(names(&tools.callable()).contains(&"Monitor"));
    // Loading a deferred tool makes it advertised, in Claude's order, and
    // its compat spec is what the source serves.
    deferral.load(["Monitor"]);
    let loaded = tools.tools();
    assert_eq!(names(&loaded), ["Bash", "Monitor", "Read", "ToolSearch"]);
    assert!(
        loaded.get("Monitor").unwrap().parameters()["properties"]
            .get("ws")
            .is_none()
    );
}
