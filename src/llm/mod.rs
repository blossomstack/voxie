pub mod gemini;
pub mod openai;

use std::sync::Arc;

use anyhow::{bail, Result};
use async_trait::async_trait;

use crate::config::LlmConfig;
use crate::core::{ChatMessage, LlmResponse, ToolDefinition};

#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn chat(
        &self,
        system_prompt: &str,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
    ) -> Result<LlmResponse>;
}

pub fn build_llm_provider(cfg: &LlmConfig) -> Result<Arc<dyn LlmProvider>> {
    match cfg.provider.to_lowercase().as_str() {
        "gemini" => Ok(Arc::new(gemini::GeminiLlm::from_gemini_config(&cfg.gemini)?)),
        "vertex" => Ok(Arc::new(gemini::GeminiLlm::from_vertex_config(&cfg.vertex)?)),
        "openai" => Ok(Arc::new(openai::OpenAiLlm::new(&cfg.openai)?)),
        other => bail!(
            "Unsupported LLM provider `{other}`. Expected one of: gemini, vertex, openai"
        ),
    }
}
