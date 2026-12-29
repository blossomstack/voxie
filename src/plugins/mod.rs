pub mod apps;
pub mod audio;
pub mod niri;
pub mod script;
pub mod system;
pub mod theme;

use crate::config::PluginsConfig;
use crate::core::PluginRegistry;

pub fn register_plugins(registry: &mut PluginRegistry, cfg: &PluginsConfig) {
    if cfg.niri.enabled {
        registry.register_plugin(&niri::NiriPlugin);
    }
    if cfg.system.enabled {
        registry.register_plugin(&system::SystemPlugin);
    }
    if cfg.audio.enabled {
        registry.register_plugin(&audio::AudioPlugin);
    }
    if cfg.theme.enabled {
        registry.register_plugin(&theme::ThemePlugin::new(cfg.theme.hook_command.clone()));
    }
    if cfg.apps.enabled {
        registry.register_plugin(&apps::AppsPlugin);
    }
    if !cfg.custom_contexts.is_empty() || !cfg.custom_tools.is_empty() {
        let script_plugin =
            script::ScriptPlugin::new(cfg.custom_contexts.clone(), cfg.custom_tools.clone());
        registry.register_plugin(&script_plugin);
    }
}
