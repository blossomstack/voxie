use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};

use crate::config::OpenAiConfig;
use crate::core::{ChatMessage, LlmResponse, Role, ToolCall, ToolDefinition};

use super::LlmProvider;

pub struct OpenAiLlm {
    client: Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl OpenAiLlm {
    pub fn new(cfg: &OpenAiConfig) -> Result<Self> {
        let api_key = cfg.resolve_api_key()?;
        Ok(Self {
            client: Client::new(),
            base_url: cfg.base_url.trim_end_matches('/').to_string(),
            api_key,
            model: cfg.model.clone(),
        })
    }
}

#[async_trait]
impl LlmProvider for OpenAiLlm {
    async fn chat(
        &self,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<LlmResponse> {
        let mut api_messages = Vec::with_capacity(messages.len() + 1);
        api_messages.push(json!({
            "role": "system",
            "content": system_prompt,
        }));

        for msg in messages {
            match msg.role {
                Role::User => {
                    api_messages.push(json!({
                        "role": "user",
                        "content": msg.content,
                    }));
                }
                Role::Assistant => {
                    if msg.tool_calls.is_empty() {
                        api_messages.push(json!({
                            "role": "assistant",
                            "content": msg.content,
                        }));
                    } else {
                        let tool_calls: Vec<Value> = msg
                            .tool_calls
                            .iter()
                            .map(|tc| {
                                json!({
                                    "id": tc.id,
                                    "type": "function",
                                    "function": {
                                        "name": tc.name,
                                        "arguments": serde_json::to_string(&tc.arguments)
                                            .unwrap_or_else(|_| "{}".to_string()),
                                    }
                                })
                            })
                            .collect();
                        let content_val = if msg.content.is_empty() {
                            Value::Null
                        } else {
                            Value::String(msg.content.clone())
                        };
                        api_messages.push(json!({
                            "role": "assistant",
                            "content": content_val,
                            "tool_calls": tool_calls,
                        }));
                    }
                }
                Role::Tool => {
                    api_messages.push(json!({
                        "role": "tool",
                        "tool_call_id": msg.tool_call_id.clone().unwrap_or_default(),
                        "content": msg.content,
                    }));
                }
            }
        }

        let mut body = json!({
            "model": self.model,
            "messages": api_messages,
        });

        if !tools.is_empty() {
            let api_tools: Vec<Value> = tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = Value::Array(api_tools);
        }

        let url = format!("{}/chat/completions", self.base_url);
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .with_context(|| format!("Failed to reach OpenAI-compatible endpoint {url}"))?;

        let status = resp.status();
        let payload: Value = resp
            .json()
            .await
            .context("Failed to parse OpenAI-compatible JSON response")?;

        if !status.is_success() {
            bail!("OpenAI-compatible API error ({status}): {payload}");
        }

        let choice_msg = &payload["choices"][0]["message"];
        let text = choice_msg["content"].as_str().map(|s| s.to_string());

        let mut tool_calls = Vec::new();
        if let Some(arr) = choice_msg["tool_calls"].as_array() {
            for (idx, item) in arr.iter().enumerate() {
                let id = item["id"]
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("call_{idx}"));
                let name = item["function"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let raw_args = item["function"]["arguments"].as_str().unwrap_or("{}");
                let arguments: Value =
                    serde_json::from_str(raw_args).unwrap_or_else(|_| json!({}));
                if !name.is_empty() {
                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments,
                    });
                }
            }
        }

        Ok(LlmResponse { text, tool_calls })
    }
}
