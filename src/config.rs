use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub llm: LlmConfig,
    pub stt: SttConfig,
    pub audio: AudioConfig,
    pub plugins: PluginsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            general: GeneralConfig::default(),
            llm: LlmConfig::default(),
            stt: SttConfig::default(),
            audio: AudioConfig::default(),
            plugins: PluginsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub max_history_turns: usize,
    pub max_tool_steps: usize,
    pub notifications: bool,
    pub system_prompt_extra: String,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            max_history_turns: 12,
            max_tool_steps: 8,
            notifications: true,
            system_prompt_extra: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct LlmConfig {
    /// "gemini" | "vertex" | "openai"
    pub provider: String,
    pub gemini: GeminiConfig,
    pub vertex: VertexConfig,
    pub openai: OpenAiConfig,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: "gemini".to_string(),
            gemini: GeminiConfig::default(),
            vertex: VertexConfig::default(),
            openai: OpenAiConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct GeminiConfig {
    pub api_key: Option<String>,
    pub api_key_env: String,
    pub model: String,
    pub base_url: String,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            api_key_env: "GEMINI_API_KEY".to_string(),
            model: "gemini-2.5-flash".to_string(),
            base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
        }
    }
}

impl GeminiConfig {
    pub fn resolve_api_key(&self) -> Result<String> {
        if let Some(key) = &self.api_key {
            if !key.trim().is_empty() {
                return Ok(key.clone());
            }
        }
        std::env::var(&self.api_key_env).with_context(|| {
            format!(
                "Gemini API key not found: set `llm.gemini.api_key` or env var `{}`",
                self.api_key_env
            )
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct VertexConfig {
    pub project_id: String,
    pub location: String,
    pub model: String,
    pub access_token: Option<String>,
    pub access_token_env: String,
}

impl Default for VertexConfig {
    fn default() -> Self {
        Self {
            project_id: String::new(),
            location: "us-central1".to_string(),
            model: "gemini-2.5-flash".to_string(),
            access_token: None,
            access_token_env: "VERTEX_ACCESS_TOKEN".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct OpenAiConfig {
    pub api_key: Option<String>,
    pub api_key_env: String,
    pub base_url: String,
    pub model: String,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            api_key_env: "OPENAI_API_KEY".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-4o-mini".to_string(),
        }
    }
}

impl OpenAiConfig {
    pub fn resolve_api_key(&self) -> Result<String> {
        if let Some(key) = &self.api_key {
            if !key.trim().is_empty() {
                return Ok(key.clone());
            }
        }
        std::env::var(&self.api_key_env).with_context(|| {
            format!(
                "OpenAI-compatible API key not found: set `api_key` or env var `{}`",
                self.api_key_env
            )
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct SttConfig {
    /// "gemini" | "vertex" | "openai"
    pub provider: String,
    pub language_hint: String,
    pub openai: OpenAiSttConfig,
}

impl Default for SttConfig {
    fn default() -> Self {
        Self {
            provider: "gemini".to_string(),
            language_hint: "Chinese and English".to_string(),
            openai: OpenAiSttConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct OpenAiSttConfig {
    pub api_key: Option<String>,
    pub api_key_env: String,
    pub base_url: String,
    pub model: String,
}

impl Default for OpenAiSttConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            api_key_env: "OPENAI_API_KEY".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            model: "whisper-1".to_string(),
        }
    }
}

impl OpenAiSttConfig {
    pub fn resolve_api_key(&self) -> Result<String> {
        if let Some(key) = &self.api_key {
            if !key.trim().is_empty() {
                return Ok(key.clone());
            }
        }
        std::env::var(&self.api_key_env).with_context(|| {
            format!(
                "OpenAI STT API key not found: set `stt.openai.api_key` or env var `{}`",
                self.api_key_env
            )
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct AudioConfig {
    pub sample_rate: u32,
    pub source: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            source: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct PluginsConfig {
    pub niri: TogglePluginConfig,
    pub system: TogglePluginConfig,
    pub audio: TogglePluginConfig,
    pub theme: ThemePluginConfig,
    pub apps: TogglePluginConfig,
    #[serde(default)]
    pub custom_contexts: Vec<CustomContextConfig>,
    #[serde(default)]
    pub custom_tools: Vec<CustomToolConfig>,
}

impl Default for PluginsConfig {
    fn default() -> Self {
        Self {
            niri: TogglePluginConfig { enabled: true },
            system: TogglePluginConfig { enabled: true },
            audio: TogglePluginConfig { enabled: true },
            theme: ThemePluginConfig::default(),
            apps: TogglePluginConfig { enabled: true },
            custom_contexts: Vec::new(),
            custom_tools: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct TogglePluginConfig {
    pub enabled: bool,
}

impl Default for TogglePluginConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct ThemePluginConfig {
    pub enabled: bool,
    pub hook_command: String,
}

impl Default for ThemePluginConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            hook_command: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CustomContextConfig {
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CustomToolConfig {
    pub name: String,
    pub description: String,
    pub command: String,
    #[serde(default = "default_object_schema")]
    pub parameters: Value,
}

fn default_object_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "properties": {}
    })
}

pub fn default_config_path() -> PathBuf {
    if let Some(dirs) = ProjectDirs::from("dev", "voxie", "voxie") {
        dirs.config_dir().join("config.toml")
    } else {
        PathBuf::from("config.toml")
    }
}

pub fn default_socket_path() -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        PathBuf::from(runtime_dir).join("voxie.sock")
    } else {
        PathBuf::from("/tmp/voxie.sock")
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let config_path = path
            .map(PathBuf::from)
            .unwrap_or_else(default_config_path);

        if !config_path.exists() {
            tracing::warn!(
                path = %config_path.display(),
                "Config file not found; using defaults"
            );
            return Ok(Self::default());
        }

        let raw = std::fs::read_to_string(&config_path)
            .with_context(|| format!("Failed to read config file {}", config_path.display()))?;
        let cfg: Config = toml::from_str(&raw)
            .with_context(|| format!("Failed to parse TOML in {}", config_path.display()))?;
        Ok(cfg)
    }
}
