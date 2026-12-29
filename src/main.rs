mod audio;
mod config;
mod core;
mod ipc;
mod llm;
mod plugins;
mod stt;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};
use tokio::sync::Mutex;
use tracing_subscriber::EnvFilter;

use crate::config::{default_config_path, default_socket_path, Config};
use crate::core::{ConversationAgent, PluginRegistry};
use crate::ipc::{
    format_response_pretty, run_daemon, send_request, DaemonState, IpcRequest, IpcResponse,
};

const EXAMPLE_CONFIG: &str = include_str!("../config.example.toml");

#[derive(Parser, Debug)]
#[command(
    name = "voxie",
    version,
    about = "Extensible Linux/Wayland launcher & voice assistant"
)]
struct Cli {
    /// Path to config.toml (defaults to ~/.config/voxie/config.toml)
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    /// Path to daemon Unix socket (defaults to $XDG_RUNTIME_DIR/voxie.sock)
    #[arg(short, long, global = true)]
    socket: Option<PathBuf>,

    /// Print raw JSON responses for client commands
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Open the interactive TUI launcher (default when no subcommand is passed)
    Ui,
    /// Run the background Voxie daemon
    Daemon,
    /// List or search live structured launcher items
    Items {
        /// Optional search query
        query: Vec<String>,
    },
    /// Toggle voice recording (start if idle; stop, transcribe, and act if recording)
    Toggle,
    /// Start voice recording
    Start,
    /// Stop voice recording, transcribe, and execute
    Stop,
    /// Send a natural-language command directly to the LLM (skips STT)
    Ask {
        /// The prompt or command to send
        text: Vec<String>,
    },
    /// Clear conversation history
    Reset,
    /// Inspect live gathered context snapshots (e.g. niri windows, audio, theme)
    Contexts,
    /// List all registered tools
    Tools,
    /// Check daemon status
    Status,
    /// Write an example config file to ~/.config/voxie/config.toml
    InitConfig {
        /// Overwrite existing config file
        #[arg(long)]
        force: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("voxie=info")),
        )
        .init();

    let cli = Cli::parse();
    let socket_path = cli.socket.unwrap_or_else(default_socket_path);
    let command = cli.command.unwrap_or(Commands::Ui);

    match command {
        Commands::Ui => {
            ui::run_tui(&socket_path).await?;
            return Ok(());
        }
        Commands::InitConfig { force } => {
            let target = cli.config.unwrap_or_else(default_config_path);
            if target.exists() && !force {
                bail!(
                    "Config already exists at {} (pass --force to overwrite)",
                    target.display()
                );
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&target, EXAMPLE_CONFIG)?;
            println!("Wrote example config to {}", target.display());
            return Ok(());
        }
        Commands::Daemon => {
            let cfg = Config::load(cli.config.as_deref())?;

            let mut registry = PluginRegistry::new();
            plugins::register_plugins(&mut registry, &cfg.plugins);
            let registry = Arc::new(registry);

            let (agent, agent_init_error) = match llm::build_llm_provider(&cfg.llm) {
                Ok(llm) => (
                    Some(ConversationAgent::new(
                        llm,
                        Arc::clone(&registry),
                        cfg.general.clone(),
                    )),
                    None,
                ),
                Err(err) => {
                    tracing::warn!(error = %err, "LLM provider unavailable; local launcher still works");
                    (None, Some(err.to_string()))
                }
            };

            let (stt, stt_init_error) = match stt::build_stt_provider(&cfg) {
                Ok(stt) => (Some(stt), None),
                Err(err) => {
                    tracing::warn!(error = %err, "STT provider unavailable; local launcher still works");
                    (None, Some(err.to_string()))
                }
            };

            let state = Arc::new(Mutex::new(DaemonState {
                config: cfg,
                registry,
                agent,
                agent_init_error,
                stt,
                stt_init_error,
                recording: None,
            }));

            run_daemon(&socket_path, state).await?;
            return Ok(());
        }
        other => {
            let req = match other {
                Commands::Items { query } => {
                    let joined = query.join(" ");
                    let query = if joined.trim().is_empty() {
                        None
                    } else {
                        Some(joined)
                    };
                    IpcRequest::Items { query }
                }
                Commands::Toggle => IpcRequest::Toggle,
                Commands::Start => IpcRequest::StartRecording,
                Commands::Stop => IpcRequest::StopRecording,
                Commands::Ask { text } => {
                    let joined = text.join(" ");
                    if joined.trim().is_empty() {
                        bail!("Please provide a message to `voxie ask`");
                    }
                    IpcRequest::Ask { text: joined }
                }
                Commands::Reset => IpcRequest::Reset,
                Commands::Contexts => IpcRequest::Contexts,
                Commands::Tools => IpcRequest::Tools,
                Commands::Status => IpcRequest::Status,
                Commands::Ui | Commands::Daemon | Commands::InitConfig { .. } => unreachable!(),
            };

            let resp = send_request(&socket_path, &req).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&resp)?);
            } else {
                println!("{}", format_response_pretty(&resp));
            }
            if matches!(resp, IpcResponse::Error { .. }) {
                std::process::exit(1);
            }
        }
    }

    Ok(())
}
