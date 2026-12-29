# voxie

Extensible Linux/Wayland **launcher + voice assistant** daemon written in Rust (`github.com/blossomstack/voxie`).

## Architecture

One background daemon (`voxie daemon`) owns a plugin registry where every plugin can expose:

- **`ItemProvider`** — live structured items (`LauncherItem { id, category, title, subtitle, badges, actions }`) rendered directly in the launcher UI with zero LLM latency.
- **`ContextProvider`** — live machine snapshots injected into the LLM system prompt on each conversational turn.
- **`Tool`** — typed JSON-schema actions executed either directly from the launcher (`Enter` / `Tab`) or via LLM tool-calling.

Because the UI talks to the daemon over a Unix socket (`$XDG_RUNTIME_DIR/voxie.sock`), you can start with the built-in lightweight TUI (`voxie ui` inside a floating `foot` window) and swap or add a GTK4/layer-shell UI later without changing any plugins.

### Built-in Plugins
- **`niri`**: live windows, workspaces, focus/close/move-to-workspace, directional navigation, overview toggle.
- **`audio`**: `pactl` volume, mute toggle, output sinks.
- **`theme`**: `gsettings` dark/light/default + `foot` live reload (`SIGUSR1`/`SIGUSR2`) + optional `hook_command`.
- **`apps`**: `.desktop` discovery + `gtk-launch`.
- **`custom_scripts`**: define extra contexts and tools directly in `config.toml` without recompiling.

### LLM & STT Providers
- **LLM (`LlmProvider`)**: Google Gemini API (`gemini`), Google Vertex AI (`vertex`), and OpenAI-compatible (`openai`).
- **STT (`SttProvider`)**: Gemini / Vertex native audio (`gemini` / `vertex`) and OpenAI-compatible `/v1/audio/transcriptions` (`openai`). Local adapters (e.g. **TinyASR** or **FunASR / SenseVoice** via `sherpa-onnx`) plug into the same `SttProvider` trait.
- **Offline-first launcher**: `voxie daemon` starts even if no LLM/STT API key is configured—the local launcher works immediately, and AI/voice activate once credentials are set.

---

## Quick Start (Arch Linux + Niri)

1. **Install Rust & build:**
   ```bash
   sudo pacman -S rust
   cd /home/xiaoguang/work/repos/voxie
   cargo build --release
   # Optional: install into ~/.local/bin
   install -Dm755 target/release/voxie ~/.local/bin/voxie
   ```

2. **Initialize config:**
   ```bash
   voxie init-config
   # Edit ~/.config/voxie/config.toml (optional: set GEMINI_API_KEY / OPENAI_API_KEY / Vertex project)
   ```

3. **Start the daemon & launch UI:**
   ```bash
   voxie daemon &
   voxie            # opens interactive TUI launcher
   ```

4. **CLI commands:**
   ```bash
   voxie items              # list all live structured items (or add --json)
   voxie contexts           # inspect live contexts sent to the LLM
   voxie tools              # list registered tools
   voxie ask "switch to dark mode and focus my browser"
   voxie toggle             # toggle voice recording
   voxie status             # check daemon, LLM, and STT status
   ```

---

## Niri Integration (`~/.config/niri/config.kdl`)

```kdl
spawn-at-startup "voxie" "daemon"

window-rule {
    match app-id=r#"^voxie-launcher$"#
    open-floating true
    default-column-width { fixed 760; }
    default-window-height { fixed 480; }
}

binds {
    // Open launcher (keyboard search + ?query AI + Ctrl+V voice)
    Mod+Space { spawn "foot" "--app-id=voxie-launcher" "-e" "voxie"; }
    // Direct push-to-talk toggle without opening the launcher
    Mod+V { spawn "voxie" "toggle"; }
}
```

### Launcher Keybindings (`voxie ui`)
| Key | Action |
|---|---|
| Type | Instant fuzzy search across windows, workspaces, apps, audio, themes |
| `↑` / `↓` or `Ctrl+P` / `Ctrl+N` | Move selection |
| `Tab` | Cycle secondary actions on selected item (e.g. *Focus* → *Close*) |
| `Enter` | Execute selected action directly |
| `?query` + `Enter` or `Ctrl+Enter` | Send query to remote LLM with live desktop context |
| `Ctrl+V` | Toggle voice recording inside the launcher |
| `Ctrl+R` | Refresh live items |
| `Esc` | Close launcher |
