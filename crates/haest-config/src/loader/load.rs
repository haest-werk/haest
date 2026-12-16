//! [`Loader::load`]: the layers read, and what the runtime is handed beside
//! the settings.

use haest_core::fs::Fs;
use haest_providers::load_custom_providers;

use super::{Loader, resolve::resolve};
use crate::{ConfigError, Keys, Loaded, handed};

impl Loader {
    /// Read every layer through `fs` and lay each over the ones before it; then
    /// read what the runtime is handed beside the settings.
    ///
    /// Beside the settings it reads `<config dir>/providers.json`, a trusted
    /// project's `.mcp.json` (with `mcp` on and the `mcp` feature), and parses `provider_routing`. It
    /// turns `project_mods` off outside a trusted dir. What is asked for and
    /// not honoured is a note in [`Loaded::notes`], not an error.
    ///
    /// # Errors
    ///
    /// A [`ConfigError`] naming where the problem is, when: a setting is
    /// unknown ([`UnknownSetting`](ConfigError::UnknownSetting)); its value
    /// is not one it takes, a project's file sets what only you may
    /// (`trusted_dirs`, `provider_routing`), a profile sets `profile`,
    /// `trusted_dirs` or `provider_routing`, or a file sets `config_dir`
    /// (only a variable or a flag may) (all [`Invalid`](ConfigError::Invalid),
    /// each naming the setting in `key`); a file the host named with
    /// [`file`](Self::file) is not there; a config file cannot be read or is
    /// not TOML; `profile` names a profile there is none of; `providers.json`
    /// is malformed.
    pub async fn load(self, fs: &dyn Fs) -> Result<Loaded, ConfigError> {
        let Loader {
            defaults,
            stack,
            env,
            key_commands,
        } = self;
        let (mut config, resolved, mut notes) = resolve(defaults, stack, fs).await?;
        let cwd = config.settings.cwd.clone();
        let project_mods = &mut config.settings.project_mods;
        handed::gate_project_mods(fs, &cwd, project_mods, resolved.trusted, &mut notes).await;
        #[cfg(feature = "mcp")]
        let mcp_servers =
            handed::mcp_servers(fs, &config, resolved.trusted, &env, &mut notes).await;
        #[cfg(not(feature = "mcp"))]
        handed::no_mcp(&config, &mut notes);
        let providers = load_custom_providers(fs, &config.settings.config_dir).await?;
        let routing = config.provider_routing.as_deref();
        let (hooks, hook_notes) = config.hooks.filled(&|name| env.get(name).cloned());
        notes.extend(hook_notes);
        Ok(Loaded {
            child_env: handed::child_env(config.env_passthrough, &env),
            passed_env: handed::passed_env(&config.env, &env, &mut notes),
            routing: handed::routing(routing, &resolved.source("provider_routing"), &mut notes),
            aliases: crate::aliases::model_aliases(
                &config.model_aliases,
                &config.provider_order,
                &mut notes,
            ),
            keys: Keys::from(env).with_key_commands(key_commands),
            config,
            resolved,
            providers,
            #[cfg(feature = "mcp")]
            mcp_servers,
            hooks,
            notes,
        })
    }
}
