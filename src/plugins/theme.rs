use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::core::{
    ContextProvider, ItemAction, ItemProvider, LauncherItem, Plugin, PluginRegistry, Tool,
    ToolDefinition,
};

pub struct ThemePlugin {
    hook_command: String,
}

impl ThemePlugin {
    pub fn new(hook_command: String) -> Self {
        Self { hook_command }
    }
}

impl Plugin for ThemePlugin {
    fn name(&self) -> &str {
        "theme"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        registry.register_context(Arc::new(ThemeContextProvider));
        registry.register_item_provider(Arc::new(ThemeItemProvider));
        registry.register_tool(Arc::new(ThemeSetColorSchemeTool {
            hook_command: self.hook_command.clone(),
        }));
    }
}

struct ThemeItemProvider;

#[async_trait]
impl ItemProvider for ThemeItemProvider {
    fn name(&self) -> &str {
        "theme"
    }

    async fn items(&self) -> Result<Vec<LauncherItem>> {
        let current = run_gsettings(&["get", "org.gnome.desktop.interface", "color-scheme"])
            .await
            .unwrap_or_default();
        let current = current.trim_matches('\'');

        let options = [
            ("dark", "Dark Mode", "prefer-dark", "Switch GTK, foot, and hooks to dark"),
            ("light", "Light Mode", "prefer-light", "Switch GTK, foot, and hooks to light"),
            ("default", "System Default Theme", "default", "Reset color-scheme to default"),
        ];

        Ok(options
            .into_iter()
            .map(|(scheme, title, gval, subtitle)| LauncherItem {
                id: format!("theme:{scheme}"),
                category: "theme".to_string(),
                title: title.to_string(),
                subtitle: subtitle.to_string(),
                badges: if current == gval {
                    vec!["active".to_string()]
                } else {
                    Vec::new()
                },
                keywords: vec!["color".to_string(), "appearance".to_string(), scheme.to_string()],
                actions: vec![ItemAction {
                    label: format!("Apply {title}"),
                    tool: "theme_set_color_scheme".to_string(),
                    arguments: json!({ "scheme": scheme }),
                }],
            })
            .collect())
    }
}

async fn run_gsettings(args: &[&str]) -> Result<String> {
    let output = Command::new("gsettings")
        .args(args)
        .output()
        .await
        .context("Failed to execute `gsettings`")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`gsettings {}` failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct ThemeContextProvider;

#[async_trait]
impl ContextProvider for ThemeContextProvider {
    fn name(&self) -> &str {
        "theme"
    }

    async fn snapshot(&self) -> Result<Value> {
        let color_scheme = run_gsettings(&["get", "org.gnome.desktop.interface", "color-scheme"])
            .await
            .unwrap_or_default();
        let gtk_theme = run_gsettings(&["get", "org.gnome.desktop.interface", "gtk-theme"])
            .await
            .unwrap_or_default();
        Ok(json!({
            "color_scheme": color_scheme.trim_matches('\''),
            "gtk_theme": gtk_theme.trim_matches('\''),
        }))
    }
}

struct ThemeSetColorSchemeTool {
    hook_command: String,
}

#[async_trait]
impl Tool for ThemeSetColorSchemeTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "theme_set_color_scheme".to_string(),
            description: "Switch the desktop color scheme between dark, light, or default (updates GTK/portal via gsettings, signals foot terminal, and runs any configured theme hook).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["scheme"],
                "properties": {
                    "scheme": {
                        "type": "string",
                        "enum": ["dark", "light", "default"],
                        "description": "Desired color scheme"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let scheme = args["scheme"].as_str().context("Missing `scheme`")?;
        let gsettings_val = match scheme {
            "dark" => "prefer-dark",
            "light" => "prefer-light",
            "default" => "default",
            other => bail!("Invalid color scheme `{other}`"),
        };

        run_gsettings(&[
            "set",
            "org.gnome.desktop.interface",
            "color-scheme",
            gsettings_val,
        ])
        .await?;

        // Best-effort live reload for `foot` terminal if running
        let foot_signal = match scheme {
            "dark" => Some("-USR1"),
            "light" => Some("-USR2"),
            _ => None,
        };
        if let Some(sig) = foot_signal {
            let _ = Command::new("pkill").args([sig, "foot"]).status().await;
        }

        // Optional user hook script for waybar / niri / wallpaper / custom themes
        if !self.hook_command.trim().is_empty() {
            let status = Command::new("sh")
                .args(["-c", &format!("{} \"$1\"", self.hook_command), "--", scheme])
                .status()
                .await
                .context("Failed to execute theme hook_command")?;
            if !status.success() {
                bail!("Theme hook_command exited with status {status}");
            }
        }

        Ok(json!({
            "ok": true,
            "color_scheme": gsettings_val,
        }))
    }
}
