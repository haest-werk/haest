use super::*;

#[test]
fn the_builders_set_what_the_struct_would() {
    let built = McpServerConfig::new(
        "s",
        McpTransport::stdio("srv")
            .with_args(["a"])
            .with_args(["b"])
            .with_env_var("K", "v")
            .with_cwd("/p"),
    );
    let written = McpServerConfig {
        name: "s".into(),
        transport: McpTransport::Stdio(StdioTransport {
            command: "srv".into(),
            args: vec!["a".into(), "b".into()],
            env: BTreeMap::from([("K".into(), "v".into())]),
            cwd: Some("/p".into()),
        }),
        interactive_tools: BTreeSet::new(),
    };
    assert_eq!(built, written);
    let asks = built.with_interactive_tools(["dialog"]);
    assert_eq!(asks.interactive_tools, BTreeSet::from(["dialog".into()]));
    let http = McpTransport::http("https://h.test/mcp").with_header("A", "1");
    assert_eq!(http.headers, BTreeMap::from([("A".into(), "1".into())]));
}

#[test]
fn debug_names_headers_and_variables_but_never_their_values() {
    let http = McpTransport::http("https://h.test/mcp")
        .with_header("Authorization", "Bearer s3cret")
        .with_header("X-Key: line-s3cret", "v");
    let stdio = McpTransport::stdio("srv").with_env_var("GITHUB_TOKEN", "ghp_s3cret");
    let config = McpServerConfig::new("s", http.clone());
    for shown in [
        format!("{http:?}"),
        format!("{stdio:?}"),
        format!("{config:?}"),
    ] {
        assert!(!shown.contains("s3cret"), "a secret in {shown}");
    }
    assert!(format!("{http:?}").contains("\"Authorization\""));
    assert!(format!("{stdio:?}").contains("\"GITHUB_TOKEN\""));
}

/// mcp-remote's shape: the token in an argument, where `.mcp.json`'s
/// `${API_TOKEN}` puts it.
#[test]
fn debug_counts_a_stdio_servers_arguments_but_never_shows_them() {
    let stdio = McpTransport::stdio("npx").with_args([
        "mcp-remote",
        "https://mcp.example.com/sse",
        "--header",
        "Authorization: Bearer tok-s3cret",
    ]);
    let config = McpServerConfig::new("remote", stdio.clone());
    for shown in [format!("{stdio:?}"), format!("{config:?}")] {
        assert!(!shown.contains("s3cret"), "a secret in {shown}");
        assert!(shown.contains("\"npx\"") && shown.contains('4'), "{shown}");
    }
}

#[test]
fn debug_shows_a_url_without_its_credentials() {
    let http = McpTransport::http("https://user:s3cret@docs.example.com/mcp?api_key=k3y");
    let config = McpServerConfig::new("docs", http.clone());
    for shown in [format!("{http:?}"), format!("{config:?}")] {
        assert!(!shown.contains("s3cret"), "the password in {shown}");
        assert!(!shown.contains("k3y"), "the query's key in {shown}");
        assert!(shown.contains("docs.example.com/mcp?api_key="), "{shown}");
    }
}
