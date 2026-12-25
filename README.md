# discord-mcp

Control your running Discord Phoenix client through MCP, CLI, and local AI providers on Linux and Windows without extracting or storing Discord authentication tokens.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Language: Rust](https://img.shields.io/badge/Rust-100%25-orange.svg)](crates/discord-mcp-host/Cargo.toml)
[![Platform: Linux & Windows](https://img.shields.io/badge/Platform-Linux%20%7C%20Windows-lightgrey.svg)](#compatibility)
[![MCP: 46 Tools](https://img.shields.io/badge/MCP-46%20Tools-brightgreen.svg)](#mcp-server-reference)

## Overview

`discord-mcp` bridges a running Discord Phoenix client (via [Sunbird](https://github.com/sunbird-tools/sunbird)) to Model Context Protocol (MCP) clients, a local CLI, and inline AI actions inside Discord.

All Discord API calls execute inside your active Discord Phoenix session through the Sunbird WASM plugin. `discord-mcp` never reads, extracts, or persists Discord authentication tokens.

- Sunbird repository: https://github.com/sunbird-tools/sunbird
- Sunbird pull requests: https://github.com/sunbird-tools/sunbird/pulls

## Architecture

Both the host binary and the Discord plugin compile from Rust with no Node.js runtime required.

```mermaid
flowchart TD
    Client["MCP clients and CLI (Claude Code, Codex, Cursor, T3, Orca)"]
    Host["discord-mcp mcp / cli"]
    Bridge["discord-mcp bridge (127.0.0.1:7842 + local AI runner)"]
    Plugin["discord-mcp.wasm (Sunbird plugin in Discord Phoenix)"]
    Discord["Active Discord Phoenix session (REST, Gateway, SQLite cache)"]

    Client <-->|"stdio JSON-RPC 2.0"| Host
    Host <-->|"Loopback HTTP + Bearer token"| Bridge
    Bridge <-->|"Loopback HTTP/SSE long-poll"| Plugin
    Plugin <-->|"Sunbird component ABI"| Discord
```

| Component | Source | Role |
| --- | --- | --- |
| Host binary (`discord-mcp`) | `crates/discord-mcp-host` | Runs `bridge` (Axum HTTP/SSE server and local AI runner), `mcp` (stdio JSON-RPC 2.0 server), and `cli`. |
| Sunbird plugin (`discord-mcp.wasm`) | `plugin/discord-mcp` | Runs inside Discord Phoenix for Gateway sync, SQLite cache queries, client RPC, hover actions, channel digests, and Settings UI. |

## Requirements

- **Prebuilt binary (recommended)**: Linux x86_64 or Windows 10 / 11 x86_64. No Rust toolchain is required to run prebuilt releases.
- **Building from source**: Rust stable toolchain (Edition 2021) with Cargo.
- **Sunbird plugin**: Discord Phoenix with Sunbird, a local Sunbird checkout (`plugin-pack`), and the `wasm32-wasip2` Rust target.
- **Optional media tools**:
  - Linux: `spectacle` for screenshots, `ffmpeg` for audio recording, and `pactl` (PipeWire or PulseAudio) for audio device listing and virtual microphone control.
  - Windows 10 / 11: PowerShell for screenshots and device queries, `ffmpeg` with a DirectShow device name for audio recording, and an external virtual audio driver (such as VB-Cable) for virtual mic routing.

## Installation

Prebuilt archives with `SHA256SUMS.txt` are published on the [GitHub Releases](https://github.com/Estereg/discord-mcp/releases) page. Both installers verify SHA-256 checksums automatically and fall back to compiling from source when needed.

### Linux

```bash
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp

# Install latest prebuilt release (add --systemd to enable background bridge service)
./scripts/install.sh --systemd
```

Other installer options:

```bash
# Build from local source instead of downloading a release binary
./scripts/install.sh --from-source --systemd

# Uninstall the binary and systemd user service (keeps ~/.config/sunbird-orca)
./scripts/install.sh --uninstall
```

To run the bridge manually without systemd:

```bash
discord-mcp bridge
```

### Windows 10 / 11

```powershell
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp

# Install latest prebuilt release and add %USERPROFILE%\.local\bin to user PATH
.\scripts\install.ps1

# Start the localhost bridge
discord-mcp bridge
```

Other installer options:

```powershell
# Build locally from source
.\scripts\install.ps1 -FromSource

# Uninstall the binary (keeps %APPDATA%\sunbird-orca)
.\scripts\install.ps1 -Uninstall
```

### Build and Install the Sunbird Plugin

```bash
# Linux
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install

# Windows
.\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
```

### First-Time Setup in Discord Phoenix

1. Start the bridge (`discord-mcp bridge`, or `systemctl --user status sunbird-orca-bridge.service` on Linux).
2. Open Discord Phoenix **Settings > Sunbird** and enable **discord-mcp**.
3. Paste your generated Bearer token into **Bridge Token** (masked on screen and scrubbed from plugin logs):
   - Linux: `~/.config/sunbird-orca/bridge.token`
   - Windows: `%APPDATA%\sunbird-orca\bridge.token`
4. Click **Bridge Status** in Settings to verify `Connected: Yes`.

Optional environment variables (port, token override, config directory, default provider, and custom binary paths) are documented in [`.env.example`](.env.example).

## MCP Client Configuration

All MCP clients connect over stdio using `discord-mcp mcp`.

### Claude Code

```bash
claude mcp add discord-mcp -- ~/.local/bin/discord-mcp mcp
```

### OpenAI Codex

Add to `~/.codex/config.toml`:

```toml
[mcp_servers.discord-mcp]
command = "discord-mcp"
args = ["mcp"]
```

### T3 Code

Add to `~/.t3/userdata/settings.json` on Linux (use the full binary path if `~/.local/bin` is not in `PATH`) or `%APPDATA%\T3 Code\settings.json` on Windows:

```json
{
  "mcpServers": {
    "discord-mcp": {
      "command": "discord-mcp",
      "args": ["mcp"]
    }
  }
}
```

### Orca, Cursor, Windsurf, and Other Stdio Clients

Register a stdio MCP server with command `discord-mcp` and arguments `["mcp"]`.

## Discord UI Features

All Discord interactions use native hover buttons, context menus, dialogs, and Settings controls. No slash commands are registered, so every action works in read-only channels as well.

### Message and Channel Actions

- **Message hover buttons** (shown on non-empty messages from other users, each toggleable in Settings):
  - **Translate**: translates the message into your configured language in one click.
  - **Summarize**: generates a summary scaled to message length.
  - **Ask AI**: opens a quick chooser for Translate, Summarize, or Explain.
- **Message context menu (`AI`)**: right-click any message to Translate, Summarize, or Explain it.
- **Inline notes**: message AI results render as non-destructive Markdown blockquotes below the original message (up to 120 notes cached in memory).
- **Channel context menu (`AI: Channel Digest`)**: right-click any channel to summarize the latest 25, 50, or 100 messages into a native dialog with a **Copy** button.

### Settings Page (`Settings > Sunbird > discord-mcp`)

All Settings labels, descriptions, dialogs, and error toasts are localized across **36 native UI language packs** with English fallback for the remaining living languages.

- **AI Provider**: `Auto`, 7 CLI text-completion providers, 10 launch-only Desktop applications, `Orca [CLI]` (informational non-completion entry), and `Custom`.
- **Model Override**: optional model identifier passed to compatible CLI providers and custom templates.
- **Language**: searchable picker covering **178 living languages** for AI output and **36 native UI language packs**. Internal AI prompts always remain in English while instructing the model to reply in the chosen language.
- **Channel summary messages**: choose `25`, `50`, or `100` recent messages for Channel Digest.
- **Excluded channels**: comma-separated channel IDs blocked from both Channel Digest and individual message AI actions.
- **Hover toggles**: individual switches for Translate, Summarize, and Ask AI buttons.
- **Custom Executable**: modal for binary path, `{prompt}` / `{model}` argument template, and execution mode (`auto`, `cli`, `stdin`, `desktop`).
- **Bridge URL**: validated loopback address (`127.0.0.1` or `localhost` only).
- **Bridge Token**: masked Sunbird secret setting scrubbed from plugin logs.
- **Bridge Status**: live dialog displaying plugin version, bridge version, connection state, uptime, active provider and model, language, and buffer counts.
- **Gateway Event Sync**: switch controlling live forwarding of 52 Gateway events to the bridge.

## AI Providers

The local AI runner resolves binaries from explicit environment variables, standard install locations, and `PATH`, with `.cmd`, `.bat`, and `.ps1` launcher handling on Windows.

- **Text-completion CLIs**: Antigravity (`agy`), OpenAI Codex (`codex`), Claude Code (`claude`), OpenCode (`opencode`), Gemini CLI (`gemini`), Ollama (`ollama`), and Cursor Agent (`cursor-agent`).
- **Custom executable**: supports `argv` templates (`{prompt}`, `{model}`) and `stdin` mode.
- **Desktop launchers (launch-only)**: Antigravity Desktop, OpenAI Codex Desktop, Claude Desktop, OpenCode Desktop, Ollama Desktop, Orca Desktop, T3 Code, Cursor, Windsurf, and VS Code. These spawn the application and return its PID without injecting prompts into the desktop UI.
- **Orca CLI**: explicitly rejected as a text-completion provider because `orca` manages workspaces and terminals rather than prompt completion.

See [`docs/provider-compatibility.md`](docs/provider-compatibility.md) for exact command lines, stdin behavior, execution mode rules, and verification status.

## CLI Usage

```bash
discord-mcp cli health
discord-mcp cli capabilities
discord-mcp cli me
discord-mcp cli guilds
discord-mcp cli online-friends
discord-mcp cli messages <channel_id> 15
discord-mcp cli send <channel_id> "Hello from Rust"
discord-mcp cli note <message_id> "> **[Note]** Inline annotation"
discord-mcp cli ai-providers
discord-mcp cli scan release 5
discord-mcp cli screenshot fullscreen
```

## MCP Server Reference

`discord-mcp mcp` implements JSON-RPC 2.0 over stdio (`protocolVersion: "2024-11-05"`) with `initialize`, `ping`, `tools/*`, `resources/*`, and `prompts/*`.

### Tools (46)

| Category | Tools |
| --- | --- |
| Account and discovery | `discord_health`, `discord_me`, `discord_guilds`, `discord_dms`, `discord_relationships`, `discord_online_friends`, `discord_favorite_gifs`, `discord_channels`, `discord_roles`, `discord_profile`, `discord_mentions`, `discord_gif_search`, `discord_sticker_packs`, `discord_soundboard` |
| Messaging and threads | `discord_messages`, `discord_send`, `discord_edit`, `discord_delete`, `discord_react`, `discord_upload`, `discord_voice_message`, `discord_forward`, `discord_poll`, `discord_threads_search`, `discord_forum_post` |
| Moderation and search | `discord_search`, `discord_scan_guilds`, `discord_members_search`, `discord_member_edit`, `discord_role_set` |
| Gateway and local cache | `discord_events`, `discord_voice_states`, `discord_sql`, `discord_cache_stats`, `discord_cache_users` |
| Inline AI and UI | `discord_ai_tasks`, `discord_ai_reply`, `discord_message_note`, `discord_ui_toast`, `discord_current_place`, `discord_rpc` |
| Media and desktop | `media_audio_devices`, `media_virtual_mic`, `media_record_audio`, `media_video_devices`, `media_screenshot` |

### Resources (3)

- `discord://current-place`: guild and channel currently open in Discord Phoenix.
- `discord://health`: bridge, plugin, queue, and runtime health.
- `discord://channels/{channel_id}/messages?limit={limit}`: recent messages from an accessible channel (numeric ID validated, limit clamped to 1..100).

### Prompts (2)

- `channel_digest`: structured digest prompt for a channel (`channel_id`, optional `limit`, optional `focus`, optional `language` defaulting to English).
- `message_analysis`: analysis prompt for a message (`message`, `instruction`, optional `language` defaulting to English).

## Security

- **No Discord token extraction**: Discord API calls run inside the active Discord Phoenix session through Sunbird.
- **Loopback-only bridge**: binds exclusively to `127.0.0.1` (default port `7842`). The plugin rejects any non-loopback `bridge_url`, including authority spoofing like `http://localhost:7842@evil.com`.
- **Constant-time Bearer authentication**: every route except `GET /health` requires a 256-bit random Bearer token verified with `subtle::ConstantTimeEq`. Secret files are written via temporary file replacement with `0600` permissions on Unix and owner-only `icacls` rules on Windows. In Discord Settings, the token uses Sunbird's masked `Secret` field.
- **Blocked auth routes**: `/discord/auth/*` and `*/mfa*` passthrough requests return `403 Forbidden`.
- **Hardened HTTP headers and bounds**: responses set `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`, and `X-Frame-Options: DENY`. Request bodies (1 MiB), AI text inputs (256 KiB), uploads (25 MiB), RPC queue (200), outbox (200), and concurrent AI jobs (4) are strictly bounded.
- **Upload path boundary**: local file uploads normalize and canonicalize paths and reject escapes outside allowed user directories.
- **Prompt injection boundary**: external Discord message content sent to AI providers is explicitly framed as untrusted data.
- **No silent fallback on explicit provider**: selecting a specific provider surfaces its errors directly rather than invoking a different tool.

## Privacy and Responsible Use

This is an unofficial third-party integration for Discord Phoenix and Sunbird. Automating regular user accounts may violate [Discord's policy on automated user accounts](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots). Use it only on accounts and servers where you have permission.

## Compatibility

| Component | Linux | Windows 10 / 11 |
| --- | --- | --- |
| `discord-mcp` Rust host | Built, tested, and verified live | Built, linted, tested, and packaged in GitHub Actions CI |
| `discord-mcp.wasm` plugin | Built, ABI-verified, and tested live in Discord Phoenix | Build script supported via PowerShell (requires local Sunbird checkout and live Windows check) |
| Desktop screenshots (`media_screenshot`) | `spectacle` (KDE Wayland) | PowerShell `System.Drawing` |
| Audio recording (`media_record_audio`) | `ffmpeg` + PulseAudio / PipeWire (`wav` or `ogg`) | `ffmpeg` DirectShow with explicit `target` device name |
| Virtual microphone (`media_virtual_mic`) | PipeWire / PulseAudio via `pactl` | Returns `501 Not Implemented` (requires external driver such as VB-Cable) |

## Testing

```bash
./scripts/test-all.sh
```

Manual checks from `crates/discord-mcp-host`:

```bash
cargo fmt -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked --verbose
cargo build --release --locked
```

## License

- Host binary (`crates/discord-mcp-host`) and plugin source (`plugin/discord-mcp`): **MIT License** ([LICENSE](LICENSE)).
- Sunbird SDK and runtime: licensed separately under the upstream [Sunbird repository](https://github.com/sunbird-tools/sunbird).
