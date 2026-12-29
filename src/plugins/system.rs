use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::core::{
    ContextProvider, ItemAction, ItemProvider, LauncherItem, Plugin, PluginRegistry, Tool,
    ToolDefinition,
};

pub struct SystemPlugin;

impl Plugin for SystemPlugin {
    fn name(&self) -> &str {
        "system"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        registry.register_context(Arc::new(SystemContextProvider));
        registry.register_item_provider(Arc::new(SystemItemProvider));
        registry.register_tool(Arc::new(BrightnessSetTool));
        registry.register_tool(Arc::new(BrightnessAdjustTool));
        registry.register_tool(Arc::new(MediaControlTool));
        registry.register_tool(Arc::new(PowerActionTool));
    }
}

#[derive(Debug, Clone)]
struct SystemSnapshot {
    time: String,
    date: String,
    battery_pct: Option<u8>,
    battery_status: Option<String>,
    brightness_pct: Option<u8>,
    network: String,
    mem_used_pct: Option<u8>,
    mem_summary: String,
    load_avg: String,
    media_status: Option<String>,
    media_title: Option<String>,
}

async fn run_cmd(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn read_battery() -> (Option<u8>, Option<String>) {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return (None, None);
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("BAT") {
            continue;
        }
        let path = entry.path();
        let cap = std::fs::read_to_string(path.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok());
        let status = std::fs::read_to_string(path.join("status"))
            .ok()
            .map(|s| s.trim().to_string());
        if cap.is_some() {
            return (cap, status);
        }
    }
    (None, None)
}

fn read_memory() -> (Option<u8>, String) {
    let Ok(content) = std::fs::read_to_string("/proc/meminfo") else {
        return (None, String::new());
    };
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    if total_kb == 0 {
        return (None, String::new());
    }
    let used_kb = total_kb.saturating_sub(avail_kb);
    let pct = ((used_kb as f64 / total_kb as f64) * 100.0).round() as u8;
    let used_gb = used_kb as f64 / (1024.0 * 1024.0);
    let total_gb = total_kb as f64 / (1024.0 * 1024.0);
    (Some(pct), format!("{used_gb:.1} / {total_gb:.1} GiB ({pct}%)"))
}

fn read_load_avg() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

async fn read_brightness() -> Option<u8> {
    let cur = run_cmd("brightnessctl", &["get"]).await?.parse::<f64>().ok()?;
    let max = run_cmd("brightnessctl", &["max"]).await?.parse::<f64>().ok()?;
    if max <= 0.0 {
        return None;
    }
    Some(((cur / max) * 100.0).round().clamp(0.0, 100.0) as u8)
}

async fn read_network() -> String {
    if let Some(out) = run_cmd(
        "nmcli",
        &["-t", "-f", "TYPE,STATE,CONNECTION", "device"],
    )
    .await
    {
        let mut active = Vec::new();
        for line in out.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 3 && parts[1] == "connected" && parts[0] != "loopback" {
                active.push(format!("{}: {}", parts[0], parts[2]));
            }
        }
        if !active.is_empty() {
            return active.join(", ");
        }
        return "Disconnected".to_string();
    }
    "Unknown".to_string()
}

async fn collect_snapshot() -> SystemSnapshot {
    let (battery_pct, battery_status) = read_battery();
    let (mem_used_pct, mem_summary) = read_memory();
    let load_avg = read_load_avg();

    let (time_str, date_str, brightness_pct, network, media_status, media_title) = tokio::join!(
        run_cmd("date", &["+%H:%M"]),
        run_cmd("date", &["+%a %Y-%m-%d"]),
        read_brightness(),
        read_network(),
        run_cmd("playerctl", &["status"]),
        run_cmd("playerctl", &["metadata", "--format", "{{artist}} - {{title}}"]),
    );

    SystemSnapshot {
        time: time_str.unwrap_or_default(),
        date: date_str.unwrap_or_default(),
        battery_pct,
        battery_status,
        brightness_pct,
        network,
        mem_used_pct,
        mem_summary,
        load_avg,
        media_status,
        media_title: media_title.filter(|s| !s.trim().is_empty() && s.trim() != "-"),
    }
}

struct SystemContextProvider;

#[async_trait]
impl ContextProvider for SystemContextProvider {
    fn name(&self) -> &str {
        "system"
    }

    async fn snapshot(&self) -> Result<Value> {
        let s = collect_snapshot().await;
        Ok(json!({
            "time": s.time,
            "date": s.date,
            "battery_percent": s.battery_pct,
            "battery_status": s.battery_status,
            "brightness_percent": s.brightness_pct,
            "network": s.network,
            "memory": s.mem_summary,
            "load_avg": s.load_avg,
            "media_status": s.media_status,
            "media_title": s.media_title,
        }))
    }
}

struct SystemItemProvider;

#[async_trait]
impl ItemProvider for SystemItemProvider {
    fn name(&self) -> &str {
        "system"
    }

    async fn items(&self) -> Result<Vec<LauncherItem>> {
        let s = collect_snapshot().await;
        let mut items = Vec::new();

        // Compact status summary item (also rendered in the launcher header bar)
        let mut status_parts = Vec::new();
        if let Some(pct) = s.battery_pct {
            let tag = match s.battery_status.as_deref() {
                Some("Charging") => " CHG",
                Some("Full") => " FULL",
                Some("Not charging") => " AC",
                _ => "",
            };
            status_parts.push(format!("BAT {pct}%{tag}"));
        }
        if let Some(bri) = s.brightness_pct {
            status_parts.push(format!("BRI {bri}%"));
        }
        if !s.network.is_empty() {
            status_parts.push(s.network.clone());
        }
        if let Some(mp) = s.mem_used_pct {
            status_parts.push(format!("MEM {mp}%"));
        }
        if !s.time.is_empty() {
            status_parts.push(format!("{} {}", s.date, s.time));
        }

        items.push(LauncherItem {
            id: "system:status".to_string(),
            category: "status".to_string(),
            title: status_parts.join("  •  "),
            subtitle: format!("Load: {}  |  RAM: {}", s.load_avg, s.mem_summary),
            badges: Vec::new(),
            keywords: vec![
                "clock".to_string(),
                "time".to_string(),
                "date".to_string(),
                "battery".to_string(),
                "wifi".to_string(),
                "network".to_string(),
                "cpu".to_string(),
                "memory".to_string(),
                "ram".to_string(),
                "bar".to_string(),
            ],
            actions: Vec::new(),
        });

        // Brightness item
        if let Some(bri) = s.brightness_pct {
            items.push(LauncherItem {
                id: "system:brightness".to_string(),
                category: "system".to_string(),
                title: format!("Brightness: {bri}%"),
                subtitle: "Adjust screen backlight (Tab for +10% / -10% / 50% / 100%)".to_string(),
                badges: vec![format!("{bri}%")],
                keywords: vec!["backlight".to_string(), "screen".to_string(), "dim".to_string()],
                actions: vec![
                    ItemAction {
                        label: "Brightness +10%".to_string(),
                        tool: "system_brightness_adjust".to_string(),
                        arguments: json!({ "delta_percent": 10 }),
                    },
                    ItemAction {
                        label: "Brightness -10%".to_string(),
                        tool: "system_brightness_adjust".to_string(),
                        arguments: json!({ "delta_percent": -10 }),
                    },
                    ItemAction {
                        label: "Brightness 50%".to_string(),
                        tool: "system_brightness_set".to_string(),
                        arguments: json!({ "percent": 50 }),
                    },
                    ItemAction {
                        label: "Brightness 100%".to_string(),
                        tool: "system_brightness_set".to_string(),
                        arguments: json!({ "percent": 100 }),
                    },
                ],
            });
        }

        // Media item (only when a player is active)
        if let Some(status) = s.media_status {
            let title = s
                .media_title
                .unwrap_or_else(|| "Active Media Player".to_string());
            items.push(LauncherItem {
                id: "system:media".to_string(),
                category: "media".to_string(),
                title,
                subtitle: "Media controls (Tab for Next / Previous)".to_string(),
                badges: vec![status],
                keywords: vec!["music".to_string(), "play".to_string(), "pause".to_string()],
                actions: vec![
                    ItemAction {
                        label: "Play / Pause".to_string(),
                        tool: "system_media".to_string(),
                        arguments: json!({ "action": "play-pause" }),
                    },
                    ItemAction {
                        label: "Next Track".to_string(),
                        tool: "system_media".to_string(),
                        arguments: json!({ "action": "next" }),
                    },
                    ItemAction {
                        label: "Previous Track".to_string(),
                        tool: "system_media".to_string(),
                        arguments: json!({ "action": "previous" }),
                    },
                ],
            });
        }

        // Power / session items
        let power_entries = [
            ("lock", "Lock Screen", "Lock with swaylock", "lock"),
            ("suspend", "Suspend", "Put machine to sleep", "sleep"),
            ("reboot", "Reboot", "Restart the system", "restart"),
            ("poweroff", "Power Off", "Shut down the machine", "shutdown"),
        ];
        for (act, title, subtitle, kw) in power_entries {
            items.push(LauncherItem {
                id: format!("system:power:{act}"),
                category: "power".to_string(),
                title: title.to_string(),
                subtitle: subtitle.to_string(),
                badges: Vec::new(),
                keywords: vec!["power".to_string(), "session".to_string(), kw.to_string()],
                actions: vec![ItemAction {
                    label: title.to_string(),
                    tool: "system_power".to_string(),
                    arguments: json!({ "action": act }),
                }],
            });
        }

        Ok(items)
    }
}

struct BrightnessSetTool;

#[async_trait]
impl Tool for BrightnessSetTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "system_brightness_set".to_string(),
            description: "Set screen brightness to an exact percentage (1-100).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["percent"],
                "properties": {
                    "percent": {
                        "type": "integer",
                        "description": "Target brightness percentage (1 to 100)"
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let pct = args["percent"]
            .as_i64()
            .context("Missing integer `percent`")?
            .clamp(1, 100);
        let arg = format!("{pct}%");
        let status = Command::new("brightnessctl")
            .args(["set", &arg])
            .status()
            .await
            .context("Failed to execute `brightnessctl`")?;
        if !status.success() {
            bail!("`brightnessctl set {arg}` failed");
        }
        Ok(json!({ "ok": true, "brightness_percent": pct }))
    }
}

struct BrightnessAdjustTool;

#[async_trait]
impl Tool for BrightnessAdjustTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "system_brightness_adjust".to_string(),
            description: "Increase or decrease screen brightness by a relative percentage (e.g. +10 or -10).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["delta_percent"],
                "properties": {
                    "delta_percent": {
                        "type": "integer",
                        "description": "Relative percentage change"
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
            format!("{delta}%+")
        } else {
            format!("{}%-", delta.abs())
        };
        let status = Command::new("brightnessctl")
            .args(["set", &arg])
            .status()
            .await
            .context("Failed to execute `brightnessctl`")?;
        if !status.success() {
            bail!("`brightnessctl set {arg}` failed");
        }
        Ok(json!({ "ok": true, "delta_percent": delta }))
    }
}

struct MediaControlTool;

#[async_trait]
impl Tool for MediaControlTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "system_media".to_string(),
            description: "Control media playback via playerctl (play-pause, next, previous, stop).".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["play-pause", "next", "previous", "stop"]
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args["action"].as_str().context("Missing `action`")?;
        match action {
            "play-pause" | "next" | "previous" | "stop" => {}
            other => bail!("Invalid media action `{other}`"),
        }
        let status = Command::new("playerctl")
            .arg(action)
            .status()
            .await
            .context("Failed to execute `playerctl`")?;
        if !status.success() {
            bail!("`playerctl {action}` failed");
        }
        Ok(json!({ "ok": true, "action": action }))
    }
}

struct PowerActionTool;

#[async_trait]
impl Tool for PowerActionTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "system_power".to_string(),
            description: "Run a session/power action: lock, suspend, reboot, or poweroff.".to_string(),
            parameters: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["lock", "suspend", "reboot", "poweroff"]
                    }
                }
            }),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = args["action"].as_str().context("Missing `action`")?;
        match action {
            "lock" => {
                Command::new("swaylock")
                    .spawn()
                    .context("Failed to spawn `swaylock`")?;
            }
            "suspend" => {
                Command::new("systemctl")
                    .arg("suspend")
                    .status()
                    .await
                    .context("Failed to run `systemctl suspend`")?;
            }
            "reboot" => {
                Command::new("systemctl")
                    .arg("reboot")
                    .status()
                    .await
                    .context("Failed to run `systemctl reboot`")?;
            }
            "poweroff" => {
                Command::new("systemctl")
                    .arg("poweroff")
                    .status()
                    .await
                    .context("Failed to run `systemctl poweroff`")?;
            }
            other => bail!("Invalid power action `{other}`"),
        }
        Ok(json!({ "ok": true, "action": action }))
    }
}
