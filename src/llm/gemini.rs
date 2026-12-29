use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::process::Command;

use crate::config::{GeminiConfig, VertexConfig};
use crate::core::{ChatMessage, LlmResponse, Role, ToolCall, ToolDefinition};

use super::LlmProvider;

#[derive(Debug, Clone)]
pub enum GeminiAuth {
    ApiKey {
        base_url: String,
        api_key: String,
        model: String,
    },
    Vertex {
        project_id: String,
        location: String,
        model: String,
        access_token: Option<String>,
        access_token_env: String,
    },
}

impl GeminiAuth {
    pub fn from_gemini_config(cfg: &GeminiConfig) -> Result<Self> {
        Ok(Self::ApiKey {
            base_url: cfg.base_url.trim_end_matches('/').to_string(),
            api_key: cfg.resolve_api_key()?,
            model: cfg.model.clone(),
        })
    }

    pub fn from_vertex_config(cfg: &VertexConfig) -> Result<Self> {
        if cfg.project_id.trim().is_empty() {
            bail!("Vertex AI requires `llm.vertex.project_id` to be set");
        }
        Ok(Self::Vertex {
            project_id: cfg.project_id.clone(),
            location: cfg.location.clone(),
            model: cfg.model.clone(),
            access_token: cfg.access_token.clone(),
            access_token_env: cfg.access_token_env.clone(),
        })
    }

    pub async fn post_generate_content(&self, client: &Client, body: &Value) -> Result<Value> {
        let resp = match self {
            Self::ApiKey {
                base_url,
                api_key,
                model,
            } => {
                let url = format!("{base_url}/models/{model}:generateContent");
                client
                    .post(&url)
                    .header("x-goog-api-key", api_key)
                    .json(body)
                    .send()
                    .await
                    .with_context(|| format!("Failed to reach Gemini API {url}"))?
            }
            Self::Vertex {
                project_id,
                location,
                model,
                access_token,
                access_token_env,
            } => {
                let token = resolve_vertex_token(access_token.as_deref(), access_token_env).await?;
                let host = if location == "global" {
                    "aiplatform.googleapis.com".to_string()
                } else {
                    format!("{location}-aiplatform.googleapis.com")
                };
                let url = format!(
                    "https://{host}/v1/projects/{project_id}/locations/{location}/publishers/google/models/{model}:generateContent"
                );
                client
                    .post(&url)
                    .bearer_auth(token)
                    .json(body)
                    .send()
                    .await
                    .with_context(|| format!("Failed to reach Vertex AI endpoint {url}"))?
            }
        };

        let status = resp.status();
        let payload: Value = resp
            .json()
            .await
            .context("Failed to parse Gemini JSON response")?;
        if !status.is_success() {
            bail!("Gemini API error ({status}): {payload}");
        }
        Ok(payload)
    }
}

async fn resolve_vertex_token(static_token: Option<&str>, env_var: &str) -> Result<String> {
    if let Some(tok) = static_token {
        if !tok.trim().is_empty() {
            return Ok(tok.trim().to_string());
        }
    }
    if let Ok(tok) = std::env::var(env_var) {
        if !tok.trim().is_empty() {
            return Ok(tok.trim().to_string());
        }
    }
    let output = Command::new("gcloud")
        .args(["auth", "print-access-token"])
        .output()
        .await
        .with_context(|| {
            format!(
                "Vertex access token not set in `{env_var}` and failed to run `gcloud auth print-access-token`"
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("`gcloud auth print-access-token` failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub struct GeminiLlm {
    client: Client,
    auth: GeminiAuth,
}

impl GeminiLlm {
    pub fn from_gemini_config(cfg: &GeminiConfig) -> Result<Self> {
        Ok(Self {
            client: Client::new(),
            auth: GeminiAuth::from_gemini_config(cfg)?,
        })
    }

    pub fn from_vertex_config(cfg: &VertexConfig) -> Result<Self> {
        Ok(Self {
            client: Client::new(),
            auth: GeminiAuth::from_vertex_config(cfg)?,
        })
    }
}

#[async_trait]
impl LlmProvider for GeminiLlm {
    async fn chat(
        &self,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<LlmResponse> {
        let mut contents: Vec<Value> = Vec::new();
        let mut i = 0;

        while i < messages.len() {
            let msg = &messages[i];
            match msg.role {
                Role::User => {
                    contents.push(json!({
                        "role": "user",
                        "parts": [{ "text": msg.content }],
                    }));
                    i += 1;
                }
                Role::Assistant => {
                    let mut parts = Vec::new();
                    if !msg.content.is_empty() {
                        parts.push(json!({ "text": msg.content }));
                    }
                    for tc in &msg.tool_calls {
                        parts.push(json!({
                            "functionCall": {
                                "name": tc.name,
                                "args": tc.arguments,
                            }
                        }));
                    }
                    if parts.is_empty() {
                        parts.push(json!({ "text": "" }));
                    }
                    contents.push(json!({
                        "role": "model",
                        "parts": parts,
                    }));
                    i += 1;
                }
                Role::Tool => {
                    // Group consecutive tool responses into a single `user` turn.
                    let mut parts = Vec::new();
                    while i < messages.len() && messages[i].role == Role::Tool {
                        let tmsg = &messages[i];
                        let parsed: Value = serde_json::from_str(&tmsg.content)
                            .unwrap_or_else(|_| json!({ "output": tmsg.content }));
                        let response_obj = if parsed.is_object() {
                            parsed
                        } else {
                            json!({ "result": parsed })
                        };
                        parts.push(json!({
                            "functionResponse": {
                                "name": tmsg.tool_name.clone().unwrap_or_else(|| "tool".to_string()),
                                "response": response_obj,
                            }
                        }));
                        i += 1;
                    }
                    contents.push(json!({
                        "role": "user",
                        "parts": parts,
                    }));
                }
            }
        }

        let mut body = json!({
            "systemInstruction": {
                "parts": [{ "text": system_prompt }],
            },
            "contents": contents,
        });

        if !tools.is_empty() {
            let decls: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    })
                })
                .collect();
            body["tools"] = json!([{ "functionDeclarations": decls }]);
        }

        let payload = self.auth.post_generate_content(&self.client, &body).await?;

        let parts = payload["candidates"][0]["content"]["parts"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        let mut texts = Vec::new();
        let mut tool_calls = Vec::new();

        for (idx, part) in parts.iter().enumerate() {
            if let Some(t) = part["text"].as_str() {
                texts.push(t.to_string());
            }
            if let Some(fc) = part.get("functionCall") {
                if let Some(name) = fc["name"].as_str() {
                    let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                    tool_calls.push(ToolCall {
                        id: format!("gemini_call_{idx}"),
                        name: name.to_string(),
                        arguments: args,
                    });
                }
            }
        }

        let text = if texts.is_empty() {
            None
        } else {
            Some(texts.join("\n"))
        };

        Ok(LlmResponse { text, tool_calls })
    }
}
