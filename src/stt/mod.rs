pub mod gemini;
pub mod openai;

use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;

use crate::config::Config;

/// Pluggable Speech-to-Text backend.
/// Future local backends (e.g. TinyASR, FunASR / sherpa-onnx) implement this same trait.
#[async_trait]
pub trait SttProvider: Send + Sync {
    async fn transcribe(&self, wav_bytes: &[u8]) -> Result<String>;
}

pub fn build_stt_provider(cfg: &Config) -> Result<Arc<dyn SttProvider>> {
    match cfg.stt.provider.to_lowercase().as_str() {
        "gemini" => Ok(Arc::new(gemini::GeminiStt::from_gemini_config(
            &cfg.llm.gemini,
            &cfg.stt.language_hint,
        )?)),
        "vertex" => Ok(Arc::new(gemini::GeminiStt::from_vertex_config(
            &cfg.llm.vertex,
            &cfg.stt.language_hint,
        )?)),
        "openai" => Ok(Arc::new(openai::OpenAiStt::new(&cfg.stt.openai)?)),
        other => bail!(
            "Unsupported STT provider `{other}`. Expected one of: gemini, vertex, openai"
        ),
    }
}
