use std::sync::Arc;

use anyhow::Result;

use crate::config::GeneralConfig;
use crate::llm::LlmProvider;

use super::registry::PluginRegistry;
use super::types::{AgentResponse, ChatMessage, ContextSnapshot, Role};

pub struct ConversationAgent {
    llm: Arc<dyn LlmProvider>,
    registry: Arc<PluginRegistry>,
    config: GeneralConfig,
    history: Vec<ChatMessage>,
}

impl ConversationAgent {
    pub fn new(
        llm: Arc<dyn LlmProvider>,
        registry: Arc<PluginRegistry>,
        config: GeneralConfig,
    ) -> Self {
        Self {
            llm,
            registry,
            config,
            history: Vec::new(),
        }
    }

    pub fn reset(&mut self) {
        self.history.clear();
    }

    pub async fn handle_user_message(
        &mut self,
        user_text: &str,
        transcript: Option<String>,
    ) -> Result<AgentResponse> {
        let contexts = self.registry.gather_contexts().await;
        let system_prompt = self.build_system_prompt(&contexts);
        let tools = self.registry.tool_definitions();

        self.history.push(ChatMessage::user(user_text));
        self.trim_history();

        let mut actions = Vec::new();
        let mut final_reply = String::new();

        for step in 0..self.config.max_tool_steps {
            let response = self.llm.chat(&system_prompt, &self.history, &tools).await?;

            if response.tool_calls.is_empty() {
                final_reply = response.text.unwrap_or_default().trim().to_string();
                self.history
                    .push(ChatMessage::assistant(&final_reply, Vec::new()));
                break;
            }

            let assistant_text = response.text.clone().unwrap_or_default();
            self.history
                .push(ChatMessage::assistant(assistant_text, response.tool_calls.clone()));

            for call in response.tool_calls {
                tracing::info!(step, tool = %call.name, args = %call.arguments, "Executing tool");
                let action = self
                    .registry
                    .execute_tool(&call.name, call.arguments.clone())
                    .await;

                self.history
                    .push(ChatMessage::tool_result(&call.id, &call.name, &action.result));

                actions.push(action);
            }

            if step + 1 == self.config.max_tool_steps {
                final_reply = "Reached maximum tool steps for this request.".to_string();
            }
        }

        self.trim_history();

        Ok(AgentResponse {
            transcript,
            reply: final_reply,
            actions,
        })
    }

    fn build_system_prompt(&self, contexts: &[ContextSnapshot]) -> String {
        let mut context_map = serde_json::Map::new();
        for snap in contexts {
            context_map.insert(snap.name.clone(), snap.data.clone());
        }
        let context_json =
            serde_json::to_string_pretty(&serde_json::Value::Object(context_map))
                .unwrap_or_else(|_| "{}".to_string());

        let mut prompt = format!(
            "You are Voxie, a fast, concise Linux desktop assistant.\n\
             Use the provided tools to act on the user's machine (e.g. navigating niri windows/workspaces, \
             adjusting audio, changing themes, launching apps).\n\
             Rules:\n\
             - Reply in the same language the user used (e.g., Chinese or English), keeping answers short and direct.\n\
             - Rely on the live machine context below for window IDs, workspace indices, audio state, etc.\n\
             - If the user's request is ambiguous (e.g. multiple matching windows), pick the most likely one or briefly ask.\n\
             - Never invent window IDs or tool names that are not present.\n\n\
             ## Live Machine Context\n\
             ```json\n{}\n```",
            context_json
        );

        if !self.config.system_prompt_extra.trim().is_empty() {
            prompt.push_str("\n\n## Extra Instructions\n");
            prompt.push_str(self.config.system_prompt_extra.trim());
        }

        prompt
    }

    fn trim_history(&mut self) {
        let max_user_turns = self.config.max_history_turns.max(1);
        let user_indices: Vec<usize> = self
            .history
            .iter()
            .enumerate()
            .filter_map(|(i, m)| (m.role == Role::User).then_some(i))
            .collect();

        if user_indices.len() > max_user_turns {
            let cut = user_indices[user_indices.len() - max_user_turns];
            self.history.drain(0..cut);
        }
    }
}
