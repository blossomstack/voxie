use anyhow::Result;
use async_trait::async_trait;
use base64::Engine;
use reqwest::Client;
use serde_json::json;

use crate::config::{GeminiConfig, VertexConfig};
use crate::llm::gemini::GeminiAuth;

use super::SttProvider;

pub struct GeminiStt {
    client: Client,
    auth: GeminiAuth,
    language_hint: String,
}

impl GeminiStt {
    pub fn from_gemini_config(cfg: &GeminiConfig, language_hint: &str) -> Result<Self> {
        Ok(Self {
            client: Client::new(),
            auth: GeminiAuth::from_gemini_config(cfg)?,
            language_hint: language_hint.to_string(),
        })
    }

    pub fn from_vertex_config(cfg: &VertexConfig, language_hint: &str) -> Result<Self> {
        Ok(Self {
            client: Client::new(),
            auth: GeminiAuth::from_vertex_config(cfg)?,
            language_hint: language_hint.to_string(),
        })
    }
}

#[async_trait]
impl SttProvider for GeminiStt {
    async fn transcribe(&self, wav_bytes: &[u8]) -> Result<String> {
        let encoded = base64::engine::general_purpose::STANDARD.encode(wav_bytes);
        let instruction = if self.language_hint.trim().is_empty() {
            "Transcribe the user's speech verbatim. Return only the transcript text, with no extra commentary.".to_string()
        } else {
            format!(
                "Transcribe the user's speech verbatim (expected languages: {}). Return only the transcript text, with no extra commentary.",
                self.language_hint
            )
        };

        let body = json!({
            "contents": [{
                "role": "user",
                "parts": [
                    { "text": instruction },
                    {
                        "inlineData": {
                            "mimeType": "audio/wav",
                            "data": encoded,
                        }
                    }
                ]
            }]
        });

        let payload = self.auth.post_generate_content(&self.client, &body).await?;
        let text = payload["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();

        Ok(text)
    }
}
