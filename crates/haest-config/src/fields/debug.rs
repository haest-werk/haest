//! [`Config`]'s Debug: every field, none of a secret's value.

use std::fmt;

use haest_providers::http::__private::UrlDebug;

use super::Config;

/// Every field, but `env` by its variables' names (a value may be a key;
/// [`Config::get`] gives the names too), `broker_url` without its
/// userinfo, query values or fragment ([`Config::get`] gives it as set),
/// and `hooks` with each header by its name ([`Config::get`] too) and each
/// URL without its credentials.
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Config {
            settings,
            profile,
            trusted_dirs,
            env_passthrough,
            env,
            mcp,
            mcp_config,
            provider_routing,
            model_aliases,
            provider_order,
            catalog_url,
            event_ring,
            stdio,
            background_session,
            control_socket,
            control_dir,
            broker_url,
            broker_access,
            hooks,
            markdown,
            spinner,
            term_status,
            ui,
            wake_on_arrival,
            theme,
        } = self;
        f.debug_struct("Config")
            .field("settings", settings)
            .field("profile", profile)
            .field("trusted_dirs", trusted_dirs)
            .field("env_passthrough", env_passthrough)
            .field("env", &env.keys().collect::<Vec<_>>())
            .field("mcp", mcp)
            .field("mcp_config", mcp_config)
            .field("provider_routing", provider_routing)
            .field("model_aliases", model_aliases)
            .field("provider_order", provider_order)
            .field("catalog_url", catalog_url)
            .field("event_ring", event_ring)
            .field("stdio", stdio)
            .field("background_session", background_session)
            .field("control_socket", control_socket)
            .field("control_dir", control_dir)
            .field("broker_url", &broker_url.as_deref().map(UrlDebug))
            .field("broker_access", broker_access)
            .field("hooks", hooks)
            .field("markdown", markdown)
            .field("spinner", spinner)
            .field("term_status", term_status)
            .field("ui", ui)
            .field("wake_on_arrival", wake_on_arrival)
            .field("theme", theme)
            .finish()
    }
}
