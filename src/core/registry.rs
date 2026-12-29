use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{json, Value};

use super::types::{ContextSnapshot, ExecutedAction, LauncherItem, ToolDefinition};

/// Supplies live machine/environment state that is injected into the LLM prompt on each turn.
#[async_trait]
pub trait ContextProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn snapshot(&self) -> Result<Value>;
}

/// Supplies structured, renderable items for the launcher UX (windows, apps, audio, themes, etc.).
#[async_trait]
pub trait ItemProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn items(&self) -> Result<Vec<LauncherItem>>;
}

/// A typed action that can be invoked directly by the launcher UI or by the LLM.
#[async_trait]
pub trait Tool: Send + Sync {
    fn definition(&self) -> ToolDefinition;
    async fn execute(&self, args: Value) -> Result<Value>;
}

/// Bundles related ItemProviders, ContextProviders, and Tools into a single extensible unit.
pub trait Plugin: Send + Sync {
    fn name(&self) -> &str;
    fn register(&self, registry: &mut PluginRegistry);
}

#[derive(Default)]
pub struct PluginRegistry {
    contexts: Vec<Arc<dyn ContextProvider>>,
    item_providers: Vec<Arc<dyn ItemProvider>>,
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_plugin(&mut self, plugin: &dyn Plugin) {
        tracing::info!(plugin = plugin.name(), "Registering plugin");
        plugin.register(self);
    }

    pub fn register_context(&mut self, provider: Arc<dyn ContextProvider>) {
        tracing::debug!(context = provider.name(), "Registered context provider");
        self.contexts.push(provider);
    }

    pub fn register_item_provider(&mut self, provider: Arc<dyn ItemProvider>) {
        tracing::debug!(items = provider.name(), "Registered item provider");
        self.item_providers.push(provider);
    }

    pub fn register_tool(&mut self, tool: Arc<dyn Tool>) {
        let def = tool.definition();
        tracing::debug!(tool = %def.name, "Registered tool");
        self.tools.insert(def.name, tool);
    }

    pub fn tool_definitions(&self) -> Vec<ToolDefinition> {
        self.tools.values().map(|t| t.definition()).collect()
    }

    pub fn get_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub async fn execute_tool(&self, name: &str, arguments: Value) -> ExecutedAction {
        match self.get_tool(name) {
            Some(tool) => match tool.execute(arguments.clone()).await {
                Ok(result) => ExecutedAction {
                    tool: name.to_string(),
                    arguments,
                    result,
                    ok: true,
                },
                Err(err) => ExecutedAction {
                    tool: name.to_string(),
                    arguments,
                    result: json!({ "error": err.to_string() }),
                    ok: false,
                },
            },
            None => ExecutedAction {
                tool: name.to_string(),
                arguments,
                result: json!({ "error": format!("Unknown tool: {name}") }),
                ok: false,
            },
        }
    }

    pub async fn gather_items(&self, query: Option<&str>) -> Vec<LauncherItem> {
        let mut all = Vec::new();
        for provider in &self.item_providers {
            let name = provider.name();
            match provider.items().await {
                Ok(mut items) => all.append(&mut items),
                Err(err) => {
                    tracing::warn!(provider = name, error = %err, "Item provider failed");
                }
            }
        }

        let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) else {
            return all;
        };

        let mut scored: Vec<(i32, LauncherItem)> = all
            .into_iter()
            .filter_map(|item| score_item(&item, q).map(|s| (s, item)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        scored.into_iter().map(|(_, item)| item).collect()
    }

    pub async fn gather_contexts(&self) -> Vec<ContextSnapshot> {
        let mut snapshots = Vec::with_capacity(self.contexts.len());
        for provider in &self.contexts {
            let name = provider.name().to_string();
            match provider.snapshot().await {
                Ok(data) => snapshots.push(ContextSnapshot { name, data }),
                Err(err) => {
                    tracing::warn!(context = %name, error = %err, "Context provider failed");
                    snapshots.push(ContextSnapshot {
                        name,
                        data: json!({ "error": err.to_string() }),
                    });
                }
            }
        }
        snapshots
    }
}

/// Simple, fast multi-token & subsequence fuzzy scorer for launcher items.
pub fn score_item(item: &LauncherItem, query: &str) -> Option<i32> {
    let q_lower = query.to_lowercase();
    let title = item.title.to_lowercase();
    let subtitle = item.subtitle.to_lowercase();
    let category = item.category.to_lowercase();
    let haystack = format!(
        "{} {} {} {} {}",
        title,
        subtitle,
        category,
        item.badges.join(" ").to_lowercase(),
        item.keywords.join(" ").to_lowercase()
    );

    let mut total_score = 0;
    for token in q_lower.split_whitespace() {
        if title == token {
            total_score += 120;
        } else if title.starts_with(token) {
            total_score += 90;
        } else if title.contains(token) {
            total_score += 65;
        } else if category == token {
            total_score += 55;
        } else if subtitle.contains(token) {
            total_score += 45;
        } else if haystack.contains(token) {
            total_score += 30;
        } else if is_subsequence(token, &title) {
            total_score += 20;
        } else {
            return None;
        }
    }

    Some(total_score)
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut chars = needle.chars();
    let Some(mut target) = chars.next() else {
        return true;
    };
    for c in haystack.chars() {
        if c == target {
            match chars.next() {
                Some(next) => target = next,
                None => return true,
            }
        }
    }
    false
}
