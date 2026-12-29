use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::core::{
    ItemAction, ItemProvider, LauncherItem, Plugin, PluginRegistry, Tool, ToolDefinition,
};

pub struct AppsPlugin;

impl Plugin for AppsPlugin {
    fn name(&self) -> &str {
        "apps"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        registry.register_item_provider(Arc::new(AppsItemProvider));
        registry.register_tool(Arc::new(AppsSearchTool));
        registry.register_tool(Arc::new(AppsLaunchTool));
    }
}

struct AppsItemProvider;

#[async_trait]
impl ItemProvider for AppsItemProvider {
    fn name(&self) -> &str {
        "apps"
    }

    async fn items(&self) -> Result<Vec<LauncherItem>> {
        let apps = tokio::task::spawn_blocking(scan_desktop_apps)
            .await
            .unwrap_or_default();

        Ok(apps
            .into_iter()
            .map(|app| LauncherItem {
                id: format!("app:{}", app.desktop_id),
                category: "app".to_string(),
                title: app.name,
                subtitle: app.comment,
                badges: Vec::new(),
                keywords: vec![app.desktop_id.clone(), "application".to_string()],
                actions: vec![ItemAction {
                    label: "Launch".to_string(),
                    tool: "apps_launch".to_string(),
                    arguments: json!({ "desktop_id": app.desktop_id }),
                }],
            })
            .collect())
    }
}

#[derive(Debug, Clone)]
struct DesktopApp {
    desktop_id: String,
    name: String,
    comment: String,
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/applications"));
    }
    dirs
}

fn scan_desktop_apps() -> Vec<DesktopApp> {
    let mut apps = Vec::new();
    for dir in desktop_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            if let Some(app) = parse_desktop_file(&path) {
                apps.push(app);
            }
        }
    }
    apps
}

fn parse_desktop_file(path: &Path) -> Option<DesktopApp> {
    let content = std::fs::read_to_string(path).ok()?;
    let desktop_id = path.file_name()?.to_str()?.to_string();
    let mut in_entry = false;
    let mut name = None;
    let mut comment = String::new();
    let mut no_display = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_entry = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(val) = trimmed.strip_prefix("Name=") {
            if name.is_none() {
                name = Some(val.to_string());
            }
        } else if let Some(val) = trimmed.strip_prefix("Comment=") {
            if comment.is_empty() {
                comment = val.to_string();
            }
        } else if trimmed == "NoDisplay=true" || trimmed == "Hidden=true" {
            no_display = true;
        }
    }

    if no_display {
        return None;
    }

    Some(DesktopApp {
        desktop_id,
        name: name?,
        comment,
    })
}

struct AppsSearchTool;

#[async_trait]
impl Tool for AppsSearchTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "apps_search".to_string(),
            description: "Search installed desktop applications by name or keyword to find their desktop_id before launching.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "App name or search keyword (e.g. 'firefox', 'terminal', 'files')"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let query = args["query"]
            .as_str()
            .context("Missing string `query`")?
            .to_lowercase();

        let matches: Vec<Value> = scan_desktop_apps()
            .into_iter()
            .filter(|a| {
                a.name.to_lowercase().contains(&query)
                    || a.desktop_id.to_lowercase().contains(&query)
                    || a.comment.to_lowercase().contains(&query)
            })
            .take(15)
            .map(|a| {
                json!({
                    "desktop_id": a.desktop_id,
                    "name": a.name,
                    "comment": a.comment,
                })
            })
            .collect();

        Ok(json!({ "matches": matches }))
    }
}

struct AppsLaunchTool;

#[async_trait]
impl Tool for AppsLaunchTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "apps_launch".to_string(),
            description: "Launch an installed desktop application by its desktop_id (e.g. 'firefox.desktop') using gtk-launch.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["desktop_id"],
                "properties": {
                    "desktop_id": {
                        "type": "string",
                        "description": "Desktop entry filename (e.g. 'firefox.desktop')"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let desktop_id = args["desktop_id"]
            .as_str()
            .context("Missing string `desktop_id`")?;
        let status = Command::new("gtk-launch")
            .arg(desktop_id)
            .status()
            .await
            .context("Failed to execute `gtk-launch`")?;
        if !status.success() {
            bail!("`gtk-launch {desktop_id}` exited with status {status}");
        }
        Ok(json!({ "ok": true, "launched": desktop_id }))
    }
}
