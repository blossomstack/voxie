use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::core::{
    ContextProvider, ItemAction, ItemProvider, LauncherItem, Plugin, PluginRegistry, Tool,
    ToolDefinition,
};

pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn name(&self) -> &str {
        "audio"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        registry.register_context(Arc::new(AudioContextProvider));
        registry.register_item_provider(Arc::new(AudioItemProvider));
        registry.register_tool(Arc::new(AudioSetVolumeTool));
        registry.register_tool(Arc::new(AudioAdjustVolumeTool));
        registry.register_tool(Arc::new(AudioSetMuteTool));
        registry.register_tool(Arc::new(AudioSetDefaultSinkTool));
    }
}

struct AudioItemProvider;

#[async_trait]
impl ItemProvider for AudioItemProvider {
    fn name(&self) -> &str {
        "audio"
    }

    async fn items(&self) -> Result<Vec<LauncherItem>> {
        let default_sink = run_pactl(&["get-default-sink"]).await.unwrap_or_default();
        let volume_raw = run_pactl(&["get-sink-volume", "@DEFAULT_SINK@"])
            .await
            .unwrap_or_default();
        let mute_raw = run_pactl(&["get-sink-mute", "@DEFAULT_SINK@"])
            .await
            .unwrap_or_default();
        let is_muted = mute_raw.contains("yes");

        let vol_pct = volume_raw
            .split_whitespace()
            .find(|tok| tok.ends_with('%'))
            .unwrap_or("?");

        let mut items = vec![
            LauncherItem {
                id: "audio:toggle-mute".to_string(),
                category: "audio".to_string(),
                title: if is_muted {
                    "Unmute Audio".to_string()
                } else {
                    "Mute Audio".to_string()
                },
                subtitle: format!("Current volume: {vol_pct}"),
                badges: if is_muted {
                    vec!["muted".to_string()]
                } else {
                    vec![vol_pct.to_string()]
                },
                keywords: vec!["volume".to_string(), "sound".to_string(), "mute".to_string()],
                actions: vec![
                    ItemAction {
                        label: if is_muted { "Unmute" } else { "Mute" }.to_string(),
                        tool: "audio_set_mute".to_string(),
                        arguments: json!({ "muted": !is_muted }),
                    },
                    ItemAction {
                        label: "Volume +10%".to_string(),
                        tool: "audio_adjust_volume".to_string(),
                        arguments: json!({ "delta_percent": 10 }),
                    },
                    ItemAction {
                        label: "Volume -10%".to_string(),
                        tool: "audio_adjust_volume".to_string(),
                        arguments: json!({ "delta_percent": -10 }),
                    },
                ],
            },
            LauncherItem {
                id: "audio:vol-up".to_string(),
                category: "audio".to_string(),
                title: "Volume Up (+10%)".to_string(),
                subtitle: format!("Current: {vol_pct}"),
                badges: vec![vol_pct.to_string()],
                keywords: vec!["louder".to_string(), "sound".to_string()],
                actions: vec![ItemAction {
                    label: "Increase +10%".to_string(),
                    tool: "audio_adjust_volume".to_string(),
                    arguments: json!({ "delta_percent": 10 }),
                }],
            },
            LauncherItem {
                id: "audio:vol-down".to_string(),
                category: "audio".to_string(),
                title: "Volume Down (-10%)".to_string(),
                subtitle: format!("Current: {vol_pct}"),
                badges: vec![vol_pct.to_string()],
                keywords: vec!["quieter".to_string(), "sound".to_string()],
                actions: vec![ItemAction {
                    label: "Decrease -10%".to_string(),
                    tool: "audio_adjust_volume".to_string(),
                    arguments: json!({ "delta_percent": -10 }),
                }],
            },
            LauncherItem {
                id: "audio:vol-50".to_string(),
                category: "audio".to_string(),
                title: "Volume 50%".to_string(),
                subtitle: "Set default output volume to 50%".to_string(),
                badges: Vec::new(),
                keywords: vec!["sound".to_string(), "audio".to_string()],
                actions: vec![ItemAction {
                    label: "Set 50%".to_string(),
                    tool: "audio_set_volume".to_string(),
                    arguments: json!({ "percent": 50 }),
                }],
            },
        ];

        if let Ok(sinks_raw) = run_pactl(&["list", "short", "sinks"]).await {
            for line in sinks_raw.lines() {
                let mut cols = line.split('\t');
                let Some(id) = cols.next() else { continue };
                let Some(name) = cols.next() else { continue };
                let is_default = name == default_sink;
                items.push(LauncherItem {
                    id: format!("audio:sink:{id}"),
                    category: "audio".to_string(),
                    title: format!("Output: {name}"),
                    subtitle: format!("Sink #{id}"),
                    badges: if is_default {
                        vec!["default".to_string()]
                    } else {
                        Vec::new()
                    },
                    keywords: vec!["sink".to_string(), "speaker".to_string(), "headphones".to_string()],
                    actions: vec![ItemAction {
                        label: "Set Default Output".to_string(),
                        tool: "audio_set_default_sink".to_string(),
                        arguments: json!({ "sink": name }),
                    }],
                });
            }
        }

        Ok(items)
    }
}

async fn run_pactl(args: &[&str]) -> Result<String> {
    let output = Command::new("pactl")
        .args(args)
        .output()
        .await
        .context("Failed to execute `pactl`")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`pactl {}` failed: {}", args.join(" "), stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct AudioContextProvider;

#[async_trait]
impl ContextProvider for AudioContextProvider {
    fn name(&self) -> &str {
        "audio"
    }

    async fn snapshot(&self) -> Result<Value> {
        let default_sink = run_pactl(&["get-default-sink"]).await.unwrap_or_default();
        let volume = run_pactl(&["get-sink-volume", "@DEFAULT_SINK@"])
            .await
            .unwrap_or_default();
        let mute = run_pactl(&["get-sink-mute", "@DEFAULT_SINK@"])
            .await
            .unwrap_or_default();
        let sinks_raw = run_pactl(&["list", "short", "sinks"])
            .await
            .unwrap_or_default();

        let sinks: Vec<Value> = sinks_raw
            .lines()
            .filter_map(|line| {
                let mut cols = line.split('\t');
                let id = cols.next()?;
                let name = cols.next()?;
                Some(json!({ "id": id, "name": name }))
            })
            .collect();

        Ok(json!({
            "default_sink": default_sink,
            "volume": volume,
            "mute": mute,
            "sinks": sinks,
        }))
    }
}

struct AudioSetVolumeTool;

#[async_trait]
impl Tool for AudioSetVolumeTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "audio_set_volume".to_string(),
            description: "Set the default audio output volume to an exact percentage (0-150).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["percent"],
                "properties": {
                    "percent": {
                        "type": "integer",
                        "description": "Target volume percentage (0 to 150)"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let pct = args["percent"]
            .as_i64()
            .context("Missing integer `percent`")?
            .clamp(0, 150);
        let arg = format!("{pct}%");
        run_pactl(&["set-sink-volume", "@DEFAULT_SINK@", &arg]).await?;
        Ok(json!({ "ok": true, "volume_percent": pct }))
    }
}

struct AudioAdjustVolumeTool;

#[async_trait]
impl Tool for AudioAdjustVolumeTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "audio_adjust_volume".to_string(),
            description: "Increase or decrease the default audio output volume by a relative percentage (e.g. +10 or -15).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["delta_percent"],
                "properties": {
                    "delta_percent": {
                        "type": "integer",
                        "description": "Relative percentage change (positive to raise, negative to lower)"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let delta = args["delta_percent"]
            .as_i64()
            .context("Missing integer `delta_percent`")?
            .clamp(-100, 100);
        let arg = if delta >= 0 {
            format!("+{delta}%")
        } else {
            format!("{delta}%")
        };
        run_pactl(&["set-sink-volume", "@DEFAULT_SINK@", &arg]).await?;
        Ok(json!({ "ok": true, "delta_percent": delta }))
    }
}

struct AudioSetMuteTool;

#[async_trait]
impl Tool for AudioSetMuteTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "audio_set_mute".to_string(),
            description: "Mute or unmute the default audio output sink.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["muted"],
                "properties": {
                    "muted": {
                        "type": "boolean",
                        "description": "true to mute, false to unmute"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let muted = args["muted"].as_bool().context("Missing boolean `muted`")?;
        let val = if muted { "1" } else { "0" };
        run_pactl(&["set-sink-mute", "@DEFAULT_SINK@", val]).await?;
        Ok(json!({ "ok": true, "muted": muted }))
    }
}

struct AudioSetDefaultSinkTool;

#[async_trait]
impl Tool for AudioSetDefaultSinkTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "audio_set_default_sink".to_string(),
            description: "Switch the default audio output device to a sink name or ID from the live audio context.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["sink"],
                "properties": {
                    "sink": {
                        "type": "string",
                        "description": "Sink name or numeric ID"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let sink = args["sink"].as_str().context("Missing string `sink`")?;
        run_pactl(&["set-default-sink", sink]).await?;
        Ok(json!({ "ok": true, "default_sink": sink }))
    }
}
