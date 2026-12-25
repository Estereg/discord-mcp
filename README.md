# discord-mcp

Control your running Discord Phoenix session through MCP, CLI, and AI agents on Linux and Windows without extracting or storing Discord authentication tokens.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Language: Rust](https://img.shields.io/badge/Rust-100%25-orange.svg)](crates/discord-mcp-host/Cargo.toml)
[![Platform: Linux & Windows](https://img.shields.io/badge/Platform-Linux%20%7C%20Windows-lightgrey.svg)](#compatibility)
[![MCP: 51 Tools](https://img.shields.io/badge/MCP-51%20Tools-brightgreen.svg)](#mcp-tool-reference)

## Overview

`discord-mcp` connects your running Discord Phoenix client (via [Sunbird](https://github.com/sunbird-tools/sunbird)) to Model Context Protocol (MCP) clients and AI coding tools, including **Claude Code**, **OpenAI Codex**, **T3 Code**, **Orca**, **Antigravity**, **OpenCode**, **Gemini CLI**, **Cursor**, **Windsurf**, **VS Code**, and **Ollama**.

Discord requests execute inside your active Discord Phoenix session through the Sunbird WASM plugin. `discord-mcp` never reads, extracts, or stores Discord authentication tokens.

- Official Sunbird repository: https://github.com/sunbird-tools/sunbird
- Official Sunbird Pull Requests: https://github.com/sunbird-tools/sunbird/pulls

## Architecture

Both the host binary and the Discord plugin compile from pure Rust with no Node.js runtime required:

```text
+-----------------------------------+        stdio JSON-RPC 2.0        +-----------------------------+
| AI Clients                        | <------------------------------> | discord-mcp mcp             |
| Claude Code / Codex / T3 / Orca   |                                  | (51 MCP tools, Rust)        |
+-----------------------------------+                                  +--------------+--------------+
                                                                                      |
                                                                                      | HTTP + Bearer token
                                                                                      | 127.0.0.1:7842
                                                                                      v
+-----------------------------------+        HTTP/SSE long-poll        +-----------------------------+
| Discord Phoenix + Sunbird         | <------------------------------> | discord-mcp bridge          |
| discord-mcp.wasm (Rust WASM)      |                                  | (Axum HTTP/SSE + AI runner) |
+-----------------------------------+                                  +-----------------------------+
```

- **`crates/discord-mcp-host`** (`discord-mcp` binary): cross-platform Rust binary providing `bridge`, `mcp`, and `cli` subcommands, plus an AI runner supporting 19 official CLI and Desktop tools as well as custom executables.
- **`plugin/discord-mcp`** (`discord-mcp.wasm` Sunbird plugin): Rust WASM component running inside Discord Phoenix with Gateway event sync, SQLite cache queries, one-click message hover actions, inline Markdown notes, and a native Discord Settings page localized in 35 languages.

## Quick Start

### Linux

```bash
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp/crates/discord-mcp-host
cargo build --release --locked
install -m 755 target/release/discord-mcp ~/.local/bin/discord-mcp

# Start the localhost bridge (127.0.0.1:7842)
discord-mcp bridge
```

Optional systemd user service (`~/.config/systemd/user/sunbird-orca-bridge.service`):

```ini
[Unit]
Description=discord-mcp Local Bridge (pure Rust)
After=default.target

[Service]
Type=simple
ExecStart=%h/.local/bin/discord-mcp bridge
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now sunbird-orca-bridge.service
```

### Windows (10 / 11)

```powershell
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp
.\scripts\install.ps1

# Start the localhost bridge
discord-mcp bridge
```

### Build the Sunbird WASM Plugin

Requires a local [Sunbird](https://github.com/sunbird-tools/sunbird) checkout with `plugin-pack` and the `wasm32-wasip2` target installed:

```bash
# Linux
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install

# Windows
.\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
```

Enable **discord-mcp** under Discord Phoenix Settings > Sunbird and paste your local Bearer token from `~/.config/sunbird-orca/bridge.token` (or `%APPDATA%\sunbird-orca\bridge.token` on Windows).

## MCP Client Integration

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

Add to `~/.t3/userdata/settings.json` on Linux (replace the command path with your installed binary path) or `%APPDATA%\T3 Code\settings.json` on Windows:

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

### Orca, Cursor, Windsurf, and Other Stdio MCP Clients

Configure the client's MCP server with command `discord-mcp` and args `["mcp"]`.

## Hover Actions, Global Language, and Inline AI Notes

Hovering any message from another user in Discord Phoenix exposes three actions that can be toggled individually in Settings:

- **Translate**: translates the message in one click into your configured language (default: Spanish), preserving tone, context, and Markdown formatting.
- **Summarize**: generates a length-adapted summary in your configured language.
- **Ask AI**: opens a quick menu to translate, summarize, explain, or queue the message for a connected MCP client.

Results render inline below the original message as a non-destructive Markdown blockquote without modifying or replacing the original text.

### Global Language Support

Changing **Language** in Settings (via the dropdown or the instant **Search Languages** modal) updates the entire plugin globally:

- **35 native UI language packs**: English, Spanish, Portuguese, French, German, Italian, Catalan, Dutch, Polish, Russian, Ukrainian, Swedish, Norwegian, Danish, Finnish, Czech/Slovak, Romanian, Hungarian, Greek, Bulgarian, Croatian/Serbian/Bosnian, Simplified Chinese, Traditional Chinese, Japanese, Korean, Arabic, Persian, Hebrew, Hindi, Bengali, Turkish, Indonesian, Malay, Vietnamese, Thai, and Tagalog/Filipino.
- **178 living languages** supported for Translate, Summarize, Explain, and Ask AI (with automatic source detection and English UI fallback for regional or minority languages).
- **English internal prompts**: all prompts and instructions sent internally to AI providers remain strictly in English while directing the model to write its response in your selected language.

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
discord-mcp cli screenshot fullscreen
```

## MCP Tool Reference

`discord-mcp mcp` exposes **51 tools**:

| Category | Tools |
| --- | --- |
| Account and Discovery | `discord_health`, `discord_me`, `discord_guilds`, `discord_dms`, `discord_relationships`, `discord_online_friends`, `discord_favorite_gifs`, `discord_channels`, `discord_roles`, `discord_profile`, `discord_mentions`, `discord_gif_search`, `discord_sticker_packs`, `discord_soundboard` |
| Messaging and Threads | `discord_messages`, `discord_send`, `discord_edit`, `discord_delete`, `discord_react`, `discord_upload`, `discord_voice_message`, `discord_forward`, `discord_poll`, `discord_threads_search`, `discord_forum_post` |
| Moderation and Search | `discord_search`, `discord_members_search`, `discord_member_edit`, `discord_role_set` |
| Gateway and Local Cache | `discord_events`, `discord_voice_states`, `discord_inbox`, `discord_sql`, `discord_cache_stats`, `discord_cache_users` |
| Inline AI and UI | `discord_ai_tasks`, `discord_ai_reply`, `discord_message_note`, `discord_ui_toast`, `discord_current_place`, `discord_rpc` |
| Media and Desktop | `media_audio_devices`, `media_virtual_mic`, `media_record_audio`, `media_audio_route`, `media_video_devices`, `media_virtual_camera`, `media_capture_frame`, `media_screenshot`, `media_screencast` |
| Orca | `orca_exec` |

## Security

- **No Discord token extraction**: Discord API calls run inside the active Discord Phoenix process through Sunbird.
- **Loopback-only binding**: the HTTP/SSE bridge binds only to `127.0.0.1` (default port `7842`), and the WASM plugin rejects non-loopback bridge URLs.
- **Timing-safe Bearer authentication**: every route except `GET /health` requires a 256-bit random Bearer token checked with `subtle::ConstantTimeEq`. Token files use `0600` permissions on Unix and owner-only `icacls` rules on Windows.
- **Security headers**: all responses set `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`, and `X-Frame-Options: DENY`.
- **Path boundary checks**: file uploads canonicalize paths and reject directory traversal or symlinks escaping allowed user directories.
- **Prompt injection boundary**: external Discord message text passed to AI providers is explicitly framed as untrusted data.
- **No silent provider fallback**: when a specific AI provider is selected, errors surface directly instead of silently invoking a different tool.
- **Allowlisted Orca CLI execution**: `POST /orca/exec` only permits predefined safe command prefixes.

## Privacy and Responsible Use

This is an unofficial third-party integration for Discord Phoenix and Sunbird. Automating regular user accounts may violate [Discord's policy on automated user accounts](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots). Use it only on accounts and servers where you have permission.

## Compatibility

| Component | Linux | Windows 10 / 11 |
| --- | --- | --- |
| `discord-mcp` Rust host (bridge, MCP, CLI) | Verified natively | Built, linted, and tested in GitHub Actions CI |
| `discord-mcp.wasm` Sunbird plugin | Verified natively in Discord Phoenix | Built via `scripts/build-plugin.ps1` (requires live Windows verification) |
| Desktop screenshots (`media_screenshot`) | `spectacle` (KDE Wayland) | PowerShell `System.Drawing` |
| Audio recording and virtual mic | `ffmpeg` + PipeWire/`pactl` | Requires `ffmpeg` DirectShow device or virtual audio driver (e.g. VB-Cable) |
| Virtual camera and screencast | Status reporting (`media_virtual_camera`, `media_screencast`) | Status reporting |

## Testing

```bash
./scripts/test-all.sh
```

Or run manually from `crates/discord-mcp-host`:

```bash
cargo clippy --all-targets -- -D warnings
cargo test --verbose
cargo build --release --locked
```

## License

- Host binary (`crates/discord-mcp-host`) and plugin source (`plugin/discord-mcp`): **MIT License** ([LICENSE](LICENSE)).
- Sunbird SDK and runtime: licensed separately under the upstream [Sunbird repository](https://github.com/sunbird-tools/sunbird).
