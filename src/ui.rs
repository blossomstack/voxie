use std::io;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Terminal;

use crate::core::{score_item, LauncherItem};
use crate::ipc::{send_request, IpcRequest, IpcResponse};

struct LauncherApp {
    all_items: Vec<LauncherItem>,
    filtered: Vec<LauncherItem>,
    query: String,
    selected: usize,
    action_idx: usize,
    status_line: String,
    recording: bool,
}

impl LauncherApp {
    fn new(items: Vec<LauncherItem>) -> Self {
        let mut app = Self {
            all_items: items,
            filtered: Vec::new(),
            query: String::new(),
            selected: 0,
            action_idx: 0,
            status_line: String::new(),
            recording: false,
        };
        app.refilter();
        app
    }

    fn refilter(&mut self) {
        let q = self.query.trim();
        if q.is_empty() {
            self.filtered = self.all_items.clone();
        } else {
            let mut scored: Vec<(i32, LauncherItem)> = self
                .all_items
                .iter()
                .filter_map(|item| score_item(item, q).map(|s| (s, item.clone())))
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
            self.filtered = scored.into_iter().map(|(_, item)| item).collect();
        }
        self.selected = 0;
        self.action_idx = 0;
    }

    fn current_item(&self) -> Option<&LauncherItem> {
        self.filtered.get(self.selected)
    }

    fn move_down(&mut self) {
        if !self.filtered.is_empty() {
            self.selected = (self.selected + 1) % self.filtered.len();
            self.action_idx = 0;
        }
    }

    fn move_up(&mut self) {
        if !self.filtered.is_empty() {
            if self.selected == 0 {
                self.selected = self.filtered.len() - 1;
            } else {
                self.selected -= 1;
            }
            self.action_idx = 0;
        }
    }

    fn cycle_action(&mut self) {
        if let Some(item) = self.current_item() {
            if !item.actions.is_empty() {
                self.action_idx = (self.action_idx + 1) % item.actions.len();
            }
        }
    }
}

pub async fn run_tui(socket_path: &Path) -> Result<()> {
    let items = fetch_items(socket_path).await?;
    let mut app = LauncherApp::new(items);

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let res = event_loop(&mut terminal, &mut app, socket_path).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    res
}

async fn fetch_items(socket_path: &Path) -> Result<Vec<LauncherItem>> {
    match send_request(socket_path, &IpcRequest::Items { query: None }).await? {
        IpcResponse::Items { items } => Ok(items),
        IpcResponse::Error { message } => anyhow::bail!("{message}"),
        _ => Ok(Vec::new()),
    }
}

async fn event_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut LauncherApp,
    socket_path: &Path,
) -> Result<()> {
    loop {
        terminal.draw(|frame| draw_ui(frame, app))?;

        if !event::poll(Duration::from_millis(50))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };

        if handle_key(key, app, socket_path).await? {
            break;
        }
    }
    Ok(())
}

/// Returns `Ok(true)` when the launcher should exit.
async fn handle_key(key: KeyEvent, app: &mut LauncherApp, socket_path: &Path) -> Result<bool> {
    match (key.modifiers, key.code) {
        (_, KeyCode::Esc) | (KeyModifiers::CONTROL, KeyCode::Char('c')) => return Ok(true),
        (_, KeyCode::Down) | (KeyModifiers::CONTROL, KeyCode::Char('j'))
        | (KeyModifiers::CONTROL, KeyCode::Char('n')) => {
            app.move_down();
        }
        (_, KeyCode::Up) | (KeyModifiers::CONTROL, KeyCode::Char('k'))
        | (KeyModifiers::CONTROL, KeyCode::Char('p')) => {
            app.move_up();
        }
        (_, KeyCode::Tab) => {
            app.cycle_action();
        }
        (KeyModifiers::CONTROL, KeyCode::Char('r')) => {
            if let Ok(items) = fetch_items(socket_path).await {
                app.all_items = items;
                app.refilter();
                app.status_line = "Refreshed live items.".to_string();
            }
        }
        (KeyModifiers::CONTROL, KeyCode::Char('v')) => {
            match send_request(socket_path, &IpcRequest::Toggle).await {
                Ok(IpcResponse::RecordingStarted) => {
                    app.recording = true;
                    app.status_line = "Listening... press Ctrl+V again to stop.".to_string();
                }
                Ok(IpcResponse::Agent(agent)) => {
                    app.recording = false;
                    let heard = agent.transcript.unwrap_or_default();
                    app.status_line = if agent.reply.is_empty() {
                        format!("Heard: {heard}")
                    } else {
                        format!("Heard: {heard} → {}", agent.reply)
                    };
                    if let Ok(items) = fetch_items(socket_path).await {
                        app.all_items = items;
                        app.refilter();
                    }
                }
                Ok(IpcResponse::Error { message }) => {
                    app.recording = false;
                    app.status_line = format!("Voice error: {message}");
                }
                Err(err) => {
                    app.recording = false;
                    app.status_line = format!("IPC error: {err}");
                }
                _ => {}
            }
        }
        (KeyModifiers::CONTROL, KeyCode::Enter) | (KeyModifiers::ALT, KeyCode::Enter) => {
            let prompt = app.query.trim().to_string();
            if !prompt.is_empty() {
                app.status_line = "Asking AI...".to_string();
                match send_request(socket_path, &IpcRequest::Ask { text: prompt }).await {
                    Ok(IpcResponse::Agent(agent)) => {
                        app.status_line = if agent.reply.is_empty() {
                            format!("Ran {} action(s).", agent.actions.len())
                        } else {
                            agent.reply
                        };
                        if let Ok(items) = fetch_items(socket_path).await {
                            app.all_items = items;
                            app.refilter();
                        }
                    }
                    Ok(IpcResponse::Error { message }) => {
                        app.status_line = format!("AI error: {message}");
                    }
                    Err(err) => {
                        app.status_line = format!("IPC error: {err}");
                    }
                    _ => {}
                }
            }
        }
        (_, KeyCode::Enter) => {
            // If query starts with `?`, route directly to AI; otherwise execute the selected item's action.
            if let Some(ai_prompt) = app.query.trim().strip_prefix('?') {
                let prompt = ai_prompt.trim().to_string();
                if !prompt.is_empty() {
                    match send_request(socket_path, &IpcRequest::Ask { text: prompt }).await {
                        Ok(IpcResponse::Agent(agent)) => {
                            app.status_line = agent.reply;
                            if let Ok(items) = fetch_items(socket_path).await {
                                app.all_items = items;
                                app.refilter();
                            }
                        }
                        Ok(IpcResponse::Error { message }) => {
                            app.status_line = format!("AI error: {message}");
                        }
                        Err(err) => {
                            app.status_line = format!("IPC error: {err}");
                        }
                        _ => {}
                    }
                }
            } else if let Some(item) = app.current_item().cloned() {
                if let Some(action) = item.actions.get(app.action_idx) {
                    let resp = send_request(
                        socket_path,
                        &IpcRequest::ExecTool {
                            tool: action.tool.clone(),
                            arguments: action.arguments.clone(),
                        },
                    )
                    .await;
                    match resp {
                        Ok(IpcResponse::Action(act)) if act.ok => return Ok(true),
                        Ok(IpcResponse::Action(act)) => {
                            app.status_line = format!("Action failed: {}", act.result);
                        }
                        Ok(IpcResponse::Error { message }) => {
                            app.status_line = format!("Error: {message}");
                        }
                        Err(err) => {
                            app.status_line = format!("IPC error: {err}");
                        }
                        _ => {}
                    }
                }
            }
        }
        (_, KeyCode::Backspace) => {
            app.query.pop();
            app.refilter();
        }
        (KeyModifiers::NONE | KeyModifiers::SHIFT, KeyCode::Char(c)) => {
            app.query.push(c);
            app.refilter();
        }
        _ => {}
    }

    Ok(false)
}

fn category_color(cat: &str) -> Color {
    match cat {
        "status" => Color::LightCyan,
        "window" => Color::Cyan,
        "workspace" => Color::Blue,
        "system" => Color::LightYellow,
        "media" => Color::LightGreen,
        "power" => Color::Red,
        "app" => Color::Green,
        "audio" => Color::Yellow,
        "theme" => Color::Magenta,
        _ => Color::Gray,
    }
}

fn draw_ui(frame: &mut ratatui::Frame<'_>, app: &LauncherApp) {
    let status_banner = app
        .all_items
        .iter()
        .find(|i| i.id == "system:status")
        .map(|i| i.title.as_str())
        .unwrap_or("");

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(if status_banner.is_empty() { 0 } else { 1 }),
            Constraint::Length(3),
            Constraint::Min(5),
            Constraint::Length(if app.status_line.is_empty() { 2 } else { 4 }),
        ])
        .split(frame.area());

    if !status_banner.is_empty() {
        let bar = Paragraph::new(Line::from(Span::styled(
            format!(" {status_banner}"),
            Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
        )));
        frame.render_widget(bar, chunks[0]);
    }

    let title = if app.recording {
        " voxie [REC] "
    } else {
        " voxie "
    };
    let title_style = if app.recording {
        Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    };

    let input = Paragraph::new(Line::from(vec![
        Span::styled("> ", Style::default().fg(Color::Cyan)),
        Span::raw(&app.query),
    ]))
    .block(
        Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(title, title_style)),
    );
    frame.render_widget(input, chunks[1]);
    frame.set_cursor_position((
        chunks[1].x + 3 + app.query.chars().count() as u16,
        chunks[1].y + 1,
    ));

    let list_items: Vec<ListItem<'_>> = app
        .filtered
        .iter()
        .map(|item| {
            let mut spans = vec![
                Span::styled(
                    format!("[{:^9}] ", item.category),
                    Style::default().fg(category_color(&item.category)),
                ),
                Span::styled(
                    item.title.clone(),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
            ];
            if !item.subtitle.is_empty() {
                spans.push(Span::styled(
                    format!("  {}", item.subtitle),
                    Style::default().fg(Color::DarkGray),
                ));
            }
            for badge in &item.badges {
                spans.push(Span::styled(
                    format!("  [{badge}]"),
                    Style::default().fg(Color::LightBlue),
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let mut list_state = ListState::default();
    if !app.filtered.is_empty() {
        list_state.select(Some(app.selected));
    }

    let list = List::new(list_items)
        .block(
            Block::default()
                .borders(Borders::LEFT | Borders::RIGHT)
                .title(format!(" {} items ", app.filtered.len())),
        )
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▸ ");
    frame.render_stateful_widget(list, chunks[2], &mut list_state);

    let action_hint = app
        .current_item()
        .and_then(|item| {
            let cur = item.actions.get(app.action_idx)?;
            let extra = if item.actions.len() > 1 {
                format!(" (Tab: {}/{})", app.action_idx + 1, item.actions.len())
            } else {
                String::new()
            };
            Some(format!("Enter: {}{extra}", cur.label))
        })
        .unwrap_or_else(|| "Info item".to_string());

    let mut footer_lines = vec![Line::from(vec![
        Span::styled(action_hint, Style::default().fg(Color::Cyan)),
        Span::styled(
            "  •  ?query / Ctrl+Enter: Ask AI  •  Ctrl+V: Voice  •  Ctrl+R: Refresh  •  Esc: Quit",
            Style::default().fg(Color::DarkGray),
        ),
    ])];

    if !app.status_line.is_empty() {
        footer_lines.push(Line::from(Span::styled(
            app.status_line.clone(),
            Style::default().fg(Color::Yellow),
        )));
    }

    let footer = Paragraph::new(footer_lines)
        .wrap(Wrap { trim: true })
        .block(Block::default().borders(Borders::TOP));
    frame.render_widget(footer, chunks[3]);
}
