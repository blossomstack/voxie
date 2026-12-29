use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::Client;
use serde_json::Value;

use crate::config::OpenAiSttConfig;

use super::SttProvider;

pub struct OpenAiStt {
    client: Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl OpenAiStt {
    pub fn new(cfg: &OpenAiSttConfig) -> Result<Self> {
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
impl SttProvider for OpenAiStt {
    async fn transcribe(&self, wav_bytes: &[u8]) -> Result<String> {
        let part = Part::bytes(wav_bytes.to_vec())
            .file_name("audio.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .text("model", self.model.clone())
            .part("file", part);

        let url = format!("{}/audio/transcriptions", self.base_url);
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.api_key)
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("Failed to reach STT endpoint {url}"))?;

        let status = resp.status();
        let payload: Value = resp
            .json()
            .await
            .context("Failed to parse STT JSON response")?;

        if !status.is_success() {
            bail!("OpenAI-compatible STT error ({status}): {payload}");
        }

        Ok(payload["text"].as_str().unwrap_or_default().trim().to_string())
    }
}
