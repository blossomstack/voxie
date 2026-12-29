use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::core::{
    ContextProvider, ItemAction, ItemProvider, LauncherItem, Plugin, PluginRegistry, Tool,
    ToolDefinition,
};

pub struct NiriPlugin;

impl Plugin for NiriPlugin {
    fn name(&self) -> &str {
        "niri"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        registry.register_context(Arc::new(NiriContextProvider));
        registry.register_item_provider(Arc::new(NiriItemProvider));
        registry.register_tool(Arc::new(NiriFocusWindowTool));
        registry.register_tool(Arc::new(NiriFocusWorkspaceTool));
        registry.register_tool(Arc::new(NiriMoveWindowToWorkspaceTool));
        registry.register_tool(Arc::new(NiriCloseWindowTool));
        registry.register_tool(Arc::new(NiriNavigateTool));
        registry.register_tool(Arc::new(NiriToggleOverviewTool));
    }
}

struct NiriItemProvider;

#[async_trait]
impl ItemProvider for NiriItemProvider {
    fn name(&self) -> &str {
        "niri"
    }

    async fn items(&self) -> Result<Vec<LauncherItem>> {
        let (windows_res, workspaces_res) =
            tokio::join!(run_niri_json("windows"), run_niri_json("workspaces"));
        let mut items = Vec::new();

        if let Ok(Value::Array(windows)) = windows_res {
            for win in windows {
                let Some(id) = win["id"].as_u64() else {
                    continue;
                };
                let title = win["title"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| win["app_id"].as_str())
                    .unwrap_or("Untitled Window")
                    .to_string();
                let app_id = win["app_id"].as_str().unwrap_or("").to_string();
                let is_focused = win["is_focused"].as_bool().unwrap_or(false);

                let mut badges = Vec::new();
                if is_focused {
                    badges.push("focused".to_string());
                }
                if let Some(ws_id) = win["workspace_id"].as_u64() {
                    badges.push(format!("ws:{ws_id}"));
                }

                items.push(LauncherItem {
                    id: format!("niri:window:{id}"),
                    category: "window".to_string(),
                    title,
                    subtitle: app_id.clone(),
                    badges,
                    keywords: vec!["niri".to_string(), "panel".to_string(), app_id],
                    actions: vec![
                        ItemAction {
                            label: "Focus".to_string(),
                            tool: "niri_focus_window".to_string(),
                            arguments: json!({ "window_id": id }),
                        },
                        ItemAction {
                            label: "Close".to_string(),
                            tool: "niri_close_window".to_string(),
                            arguments: json!({ "window_id": id }),
                        },
                    ],
                });
            }
        }

        if let Ok(Value::Array(workspaces)) = workspaces_res {
            for ws in workspaces {
                let idx = ws["idx"].as_u64().unwrap_or(0);
                let name = ws["name"].as_str().unwrap_or("");
                let output = ws["output"].as_str().unwrap_or("").to_string();
                let is_active = ws["is_active"].as_bool().unwrap_or(false);
                let is_focused = ws["is_focused"].as_bool().unwrap_or(false);

                let ws_ref = if !name.is_empty() {
                    name.to_string()
                } else {
                    idx.to_string()
                };
                let title = if !name.is_empty() {
                    format!("Workspace {idx}: {name}")
                } else {
                    format!("Workspace {idx}")
                };

                let mut badges = Vec::new();
                if is_focused {
                    badges.push("focused".to_string());
                } else if is_active {
                    badges.push("active".to_string());
                }

                items.push(LauncherItem {
                    id: format!("niri:workspace:{idx}:{name}"),
                    category: "workspace".to_string(),
                    title,
                    subtitle: output,
                    badges,
                    keywords: vec!["niri".to_string(), "ws".to_string()],
                    actions: vec![ItemAction {
                        label: "Switch Workspace".to_string(),
                        tool: "niri_focus_workspace".to_string(),
                        arguments: json!({ "workspace": ws_ref }),
                    }],
                });
            }
        }

        items.push(LauncherItem {
            id: "niri:overview".to_string(),
            category: "window".to_string(),
            title: "Toggle Niri Overview".to_string(),
            subtitle: "Show all workspaces and windows".to_string(),
            badges: Vec::new(),
            keywords: vec!["niri".to_string(), "expose".to_string(), "overview".to_string()],
            actions: vec![ItemAction {
                label: "Toggle Overview".to_string(),
                tool: "niri_toggle_overview".to_string(),
                arguments: json!({}),
            }],
        });

        Ok(items)
    }
}

async fn run_niri_msg(args: &[&str]) -> Result<String> {
    let output = Command::new("niri")
        .arg("msg")
        .args(args)
        .output()
        .await
        .context("Failed to execute `niri msg`")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`niri msg {}` failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

async fn run_niri_json(subcmd: &str) -> Result<Value> {
    let out = run_niri_msg(&["-j", subcmd]).await?;
    let val: Value = serde_json::from_str(&out)
        .with_context(|| format!("Failed to parse JSON from `niri msg -j {subcmd}`"))?;
    Ok(val)
}

struct NiriContextProvider;

#[async_trait]
impl ContextProvider for NiriContextProvider {
    fn name(&self) -> &str {
        "niri"
    }

    async fn snapshot(&self) -> Result<Value> {
        let (windows, workspaces, focused) = tokio::join!(
            run_niri_json("windows"),
            run_niri_json("workspaces"),
            run_niri_json("focused-window"),
        );

        Ok(json!({
            "focused_window": focused.unwrap_or(Value::Null),
            "workspaces": workspaces.unwrap_or_else(|e| json!({ "error": e.to_string() })),
            "windows": windows.unwrap_or_else(|e| json!({ "error": e.to_string() })),
        }))
    }
}

struct NiriFocusWindowTool;

#[async_trait]
impl Tool for NiriFocusWindowTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_focus_window".to_string(),
            description: "Focus a specific niri window/panel by its numeric window ID from the live niri context.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["window_id"],
                "properties": {
                    "window_id": {
                        "type": "integer",
                        "description": "Numeric ID of the window to focus"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let id = args["window_id"]
            .as_u64()
            .context("Missing integer `window_id`")?;
        let id_str = id.to_string();
        run_niri_msg(&["action", "focus-window", "--id", &id_str]).await?;
        Ok(json!({ "ok": true, "focused_window_id": id }))
    }
}

struct NiriFocusWorkspaceTool;

#[async_trait]
impl Tool for NiriFocusWorkspaceTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_focus_workspace".to_string(),
            description: "Switch to a niri workspace by 1-based index or workspace name.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["workspace"],
                "properties": {
                    "workspace": {
                        "type": "string",
                        "description": "Workspace index (e.g. '1', '2') or workspace name"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let ws = args["workspace"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| args["workspace"].as_u64().map(|n| n.to_string()))
            .context("Missing `workspace`")?;
        run_niri_msg(&["action", "focus-workspace", &ws]).await?;
        Ok(json!({ "ok": true, "workspace": ws }))
    }
}

struct NiriMoveWindowToWorkspaceTool;

#[async_trait]
impl Tool for NiriMoveWindowToWorkspaceTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_move_window_to_workspace".to_string(),
            description: "Move a window (or the currently focused window if window_id is omitted) to another niri workspace.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["workspace"],
                "properties": {
                    "workspace": {
                        "type": "string",
                        "description": "Target workspace index (e.g. '1', '2') or name"
                    },
                    "window_id": {
                        "type": "integer",
                        "description": "Optional numeric window ID; if omitted, moves the focused window"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let ws = args["workspace"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| args["workspace"].as_u64().map(|n| n.to_string()))
            .context("Missing `workspace`")?;

        if let Some(id) = args["window_id"].as_u64() {
            let id_str = id.to_string();
            run_niri_msg(&["action", "focus-window", "--id", &id_str]).await?;
        }
        run_niri_msg(&["action", "move-window-to-workspace", &ws]).await?;
        Ok(json!({ "ok": true, "moved_to_workspace": ws }))
    }
}

struct NiriCloseWindowTool;

#[async_trait]
impl Tool for NiriCloseWindowTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_close_window".to_string(),
            description: "Close a niri window by numeric ID (or the focused window if omitted).".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "window_id": {
                        "type": "integer",
                        "description": "Optional numeric ID of the window to close"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(id) = args["window_id"].as_u64() {
            let id_str = id.to_string();
            run_niri_msg(&["action", "close-window", "--id", &id_str]).await?;
            Ok(json!({ "ok": true, "closed_window_id": id }))
        } else {
            run_niri_msg(&["action", "close-window"]).await?;
            Ok(json!({ "ok": true, "closed": "focused" }))
        }
    }
}

struct NiriNavigateTool;

#[async_trait]
impl Tool for NiriNavigateTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_navigate".to_string(),
            description: "Move focus directionally between niri columns/windows/workspaces.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["direction"],
                "properties": {
                    "direction": {
                        "type": "string",
                        "enum": ["left", "right", "up", "down", "workspace_up", "workspace_down"],
                        "description": "Direction to move focus"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let dir = args["direction"]
            .as_str()
            .context("Missing `direction`")?;
        let action = match dir {
            "left" => "focus-column-left",
            "right" => "focus-column-right",
            "up" => "focus-window-up",
            "down" => "focus-window-down",
            "workspace_up" => "focus-workspace-up",
            "workspace_down" => "focus-workspace-down",
            other => bail!("Invalid direction `{other}`"),
        };
        run_niri_msg(&["action", action]).await?;
        Ok(json!({ "ok": true, "action": action }))
    }
}

struct NiriToggleOverviewTool;

#[async_trait]
impl Tool for NiriToggleOverviewTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "niri_toggle_overview".to_string(),
            description: "Toggle niri's overview mode showing all workspaces and windows.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {}
            }),
        }
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        run_niri_msg(&["action", "toggle-overview"]).await?;
        Ok(json!({ "ok": true }))
    }
}
