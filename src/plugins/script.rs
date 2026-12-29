use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::config::{CustomContextConfig, CustomToolConfig};
use crate::core::{ContextProvider, Plugin, PluginRegistry, Tool, ToolDefinition};

/// Registers user-defined shell/script contexts and tools from `config.toml`
/// so Voxie can be extended without recompiling.
pub struct ScriptPlugin {
    contexts: Vec<CustomContextConfig>,
    tools: Vec<CustomToolConfig>,
}

impl ScriptPlugin {
    pub fn new(contexts: Vec<CustomContextConfig>, tools: Vec<CustomToolConfig>) -> Self {
        Self { contexts, tools }
    }
}

impl Plugin for ScriptPlugin {
    fn name(&self) -> &str {
        "custom_scripts"
    }

    fn register(&self, registry: &mut PluginRegistry) {
        for ctx in &self.contexts {
            registry.register_context(Arc::new(ScriptContextProvider {
                name: ctx.name.clone(),
                command: ctx.command.clone(),
            }));
        }
        for tool in &self.tools {
            registry.register_tool(Arc::new(ScriptTool {
                cfg: tool.clone(),
            }));
        }
    }
}

struct ScriptContextProvider {
    name: String,
    command: String,
}

#[async_trait]
impl ContextProvider for ScriptContextProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn snapshot(&self) -> Result<Value> {
        let output = Command::new("sh")
            .args(["-c", &self.command])
            .output()
            .await
            .with_context(|| format!("Failed to run custom context `{}`", self.name))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("Custom context `{}` failed: {}", self.name, stderr.trim());
        }
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(serde_json::from_str(&stdout).unwrap_or_else(|_| Value::String(stdout)))
    }
}

struct ScriptTool {
    cfg: CustomToolConfig,
}

#[async_trait]
impl Tool for ScriptTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: self.cfg.name.clone(),
            description: self.cfg.description.clone(),
            parameters: self.cfg.parameters.clone(),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let mut cmd_str = self.cfg.command.clone();
        if let Some(obj) = args.as_object() {
            for (k, v) in obj {
                let raw = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                let escaped = shell_escape(&raw);
                cmd_str = cmd_str.replace(&format!("{{{k}}}"), &escaped);
            }
        }

        let output = Command::new("sh")
            .args(["-c", &cmd_str])
            .output()
            .await
            .with_context(|| format!("Failed to run custom tool `{}`", self.cfg.name))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

        if !output.status.success() {
            bail!("Custom tool `{}` failed: {}", self.cfg.name, stderr);
        }

        Ok(json!({
            "ok": true,
            "stdout": stdout,
        }))
    }
}

fn shell_escape(input: &str) -> String {
    let escaped = input.replace('\'', "'\\''");
    format!("'{escaped}'")
}
