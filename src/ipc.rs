use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::audio::RecordingSession;
use crate::config::Config;
use crate::core::{
    AgentResponse, ContextSnapshot, ConversationAgent, ExecutedAction, LauncherItem,
    PluginRegistry, ToolDefinition,
};
use crate::stt::SttProvider;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    Items {
        #[serde(default)]
        query: Option<String>,
    },
    ExecTool {
        tool: String,
        #[serde(default)]
        arguments: Value,
    },
    Toggle,
    StartRecording,
    StopRecording,
    Ask {
        text: String,
    },
    Reset,
    Contexts,
    Tools,
    Status,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcResponse {
    Items { items: Vec<LauncherItem> },
    Action(ExecutedAction),
    RecordingStarted,
    Agent(AgentResponse),
    Contexts { contexts: Vec<ContextSnapshot> },
    Tools { tools: Vec<ToolDefinition> },
    Status {
        recording: bool,
        llm_ready: bool,
        stt_ready: bool,
    },
    Ok { message: String },
    Error { message: String },
}

pub struct DaemonState {
    pub config: Config,
    pub registry: Arc<PluginRegistry>,
    pub agent: Option<ConversationAgent>,
    pub agent_init_error: Option<String>,
    pub stt: Option<Arc<dyn SttProvider>>,
    pub stt_init_error: Option<String>,
    pub recording: Option<RecordingSession>,
}

pub async fn run_daemon(socket_path: &Path, state: Arc<Mutex<DaemonState>>) -> Result<()> {
    if socket_path.exists() {
        let _ = std::fs::remove_file(socket_path);
    }
    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("Failed to bind Unix socket {}", socket_path.display()))?;
    tracing::info!(socket = %socket_path.display(), "Voxie daemon listening");

    loop {
        let (stream, _) = listener.accept().await?;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(err) = handle_connection(stream, state).await {
                tracing::error!(error = %err, "IPC connection error");
            }
        });
    }
}

async fn handle_connection(stream: UnixStream, state: Arc<Mutex<DaemonState>>) -> Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let bytes = reader.read_line(&mut line).await?;
    if bytes == 0 {
        return Ok(());
    }

    let response = match serde_json::from_str::<IpcRequest>(&line) {
        Ok(req) => process_request(req, state).await,
        Err(err) => IpcResponse::Error {
            message: format!("Invalid IPC request: {err}"),
        },
    };

    let mut out = serde_json::to_string(&response)?;
    out.push('\n');
    write_half.write_all(out.as_bytes()).await?;
    write_half.flush().await?;
    Ok(())
}

async fn process_request(req: IpcRequest, state: Arc<Mutex<DaemonState>>) -> IpcResponse {
    match req {
        IpcRequest::Items { query } => {
            let registry = {
                let guard = state.lock().await;
                Arc::clone(&guard.registry)
            };
            let items = registry.gather_items(query.as_deref()).await;
            IpcResponse::Items { items }
        }
        IpcRequest::ExecTool { tool, arguments } => {
            let registry = {
                let guard = state.lock().await;
                Arc::clone(&guard.registry)
            };
            let action = registry.execute_tool(&tool, arguments).await;
            IpcResponse::Action(action)
        }
        IpcRequest::Status => {
            let guard = state.lock().await;
            IpcResponse::Status {
                recording: guard.recording.is_some(),
                llm_ready: guard.agent.is_some(),
                stt_ready: guard.stt.is_some(),
            }
        }
        IpcRequest::Reset => {
            let mut guard = state.lock().await;
            if let Some(agent) = guard.agent.as_mut() {
                agent.reset();
            }
            IpcResponse::Ok {
                message: "Conversation history cleared.".to_string(),
            }
        }
        IpcRequest::Contexts => {
            let registry = {
                let guard = state.lock().await;
                Arc::clone(&guard.registry)
            };
            let contexts = registry.gather_contexts().await;
            IpcResponse::Contexts { contexts }
        }
        IpcRequest::Tools => {
            let guard = state.lock().await;
            let tools = guard.registry.tool_definitions();
            IpcResponse::Tools { tools }
        }
        IpcRequest::Ask { text } => {
            let mut guard = state.lock().await;
            let notify_enabled = guard.config.general.notifications;
            let Some(agent) = guard.agent.as_mut() else {
                let reason = guard
                    .agent_init_error
                    .clone()
                    .unwrap_or_else(|| "LLM provider not configured".to_string());
                return IpcResponse::Error { message: reason };
            };
            match agent.handle_user_message(&text, None).await {
                Ok(resp) => {
                    if notify_enabled && !resp.reply.is_empty() {
                        notify("Voxie", &resp.reply).await;
                    }
                    IpcResponse::Agent(resp)
                }
                Err(err) => IpcResponse::Error {
                    message: err.to_string(),
                },
            }
        }
        IpcRequest::StartRecording => start_recording(state).await,
        IpcRequest::StopRecording => stop_and_process(state).await,
        IpcRequest::Toggle => {
            let is_recording = {
                let guard = state.lock().await;
                guard.recording.is_some()
            };
            if is_recording {
                stop_and_process(state).await
            } else {
                start_recording(state).await
            }
        }
    }
}

async fn start_recording(state: Arc<Mutex<DaemonState>>) -> IpcResponse {
    let mut guard = state.lock().await;
    if guard.recording.is_some() {
        return IpcResponse::Error {
            message: "Already recording.".to_string(),
        };
    }
    if guard.stt.is_none() {
        let reason = guard
            .stt_init_error
            .clone()
            .unwrap_or_else(|| "STT provider not configured".to_string());
        return IpcResponse::Error { message: reason };
    }
    match RecordingSession::start(&guard.config.audio) {
        Ok(session) => {
            guard.recording = Some(session);
            if guard.config.general.notifications {
                notify("Voxie", "Listening...").await;
            }
            IpcResponse::RecordingStarted
        }
        Err(err) => IpcResponse::Error {
            message: err.to_string(),
        },
    }
}

async fn stop_and_process(state: Arc<Mutex<DaemonState>>) -> IpcResponse {
    let (session, stt, notify_enabled) = {
        let mut guard = state.lock().await;
        let Some(session) = guard.recording.take() else {
            return IpcResponse::Error {
                message: "Not currently recording.".to_string(),
            };
        };
        let Some(stt) = guard.stt.as_ref().map(Arc::clone) else {
            return IpcResponse::Error {
                message: guard
                    .stt_init_error
                    .clone()
                    .unwrap_or_else(|| "STT provider not configured".to_string()),
            };
        };
        (session, stt, guard.config.general.notifications)
    };

    let wav = match session.stop().await {
        Ok(bytes) => bytes,
        Err(err) => {
            return IpcResponse::Error {
                message: format!("Failed to stop recording: {err}"),
            };
        }
    };

    let transcript = match stt.transcribe(&wav).await {
        Ok(t) if !t.trim().is_empty() => t,
        Ok(_) => {
            return IpcResponse::Error {
                message: "No speech detected in recording.".to_string(),
            };
        }
        Err(err) => {
            return IpcResponse::Error {
                message: format!("STT failed: {err}"),
            };
        }
    };

    tracing::info!(transcript = %transcript, "Transcribed speech");

    let mut guard = state.lock().await;
    let Some(agent) = guard.agent.as_mut() else {
        return IpcResponse::Error {
            message: guard
                .agent_init_error
                .clone()
                .unwrap_or_else(|| "LLM provider not configured".to_string()),
        };
    };
    match agent
        .handle_user_message(&transcript, Some(transcript.clone()))
        .await
    {
        Ok(resp) => {
            if notify_enabled {
                let body = if resp.reply.is_empty() {
                    format!("Heard: {transcript}")
                } else {
                    format!("{transcript}\n→ {}", resp.reply)
                };
                notify("Voxie", &body).await;
            }
            IpcResponse::Agent(resp)
        }
        Err(err) => IpcResponse::Error {
            message: err.to_string(),
        },
    }
}

pub async fn send_request(socket_path: &Path, req: &IpcRequest) -> Result<IpcResponse> {
    let mut stream = UnixStream::connect(socket_path).await.with_context(|| {
        format!(
            "Could not connect to Voxie daemon at {} (is `voxie daemon` running?)",
            socket_path.display()
        )
    })?;

    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    stream.write_all(payload.as_bytes()).await?;
    stream.flush().await?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let resp: IpcResponse =
        serde_json::from_str(&line).context("Failed to parse daemon IPC response")?;
    Ok(resp)
}

async fn notify(summary: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "voxie", "-t", "3000", summary, body])
        .status()
        .await;
}

pub fn format_response_pretty(resp: &IpcResponse) -> String {
    match resp {
        IpcResponse::Items { items } => items
            .iter()
            .map(|i| {
                let badges = if i.badges.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", i.badges.join(", "))
                };
                if i.subtitle.is_empty() {
                    format!("[{}] {}{}", i.category, i.title, badges)
                } else {
                    format!("[{}] {} — {}{}", i.category, i.title, i.subtitle, badges)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        IpcResponse::Action(act) => {
            let mark = if act.ok { "✓" } else { "✗" };
            format!("[{mark}] {}({}) -> {}", act.tool, act.arguments, act.result)
        }
        IpcResponse::RecordingStarted => "Listening...".to_string(),
        IpcResponse::Status {
            recording,
            llm_ready,
            stt_ready,
        } => format!(
            "Status: {} | LLM: {} | STT: {}",
            if *recording { "recording" } else { "idle" },
            if *llm_ready { "ready" } else { "not configured" },
            if *stt_ready { "ready" } else { "not configured" },
        ),
        IpcResponse::Ok { message } => message.clone(),
        IpcResponse::Error { message } => format!("Error: {message}"),
        IpcResponse::Contexts { contexts } => {
            serde_json::to_string_pretty(contexts).unwrap_or_else(|_| "[]".to_string())
        }
        IpcResponse::Tools { tools } => {
            let items: Vec<Value> = tools
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "name": t.name,
                        "description": t.description,
                    })
                })
                .collect();
            serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
        }
        IpcResponse::Agent(agent) => {
            let mut out = String::new();
            if let Some(t) = &agent.transcript {
                out.push_str(&format!("Heard: {t}\n"));
            }
            for act in &agent.actions {
                let mark = if act.ok { "✓" } else { "✗" };
                out.push_str(&format!("[{mark}] {}({})\n", act.tool, act.arguments));
            }
            if !agent.reply.is_empty() {
                out.push_str(&agent.reply);
            }
            out.trim_end().to_string()
        }
    }
}
