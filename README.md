# discord-mcp

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Node.js](https://img.shields.io/badge/Node.js-22%2B-339933.svg)](https://nodejs.org/)
[![MCP](https://img.shields.io/badge/MCP-2024--11--05-6f42c1.svg)](https://modelcontextprotocol.io/)
[![Platforms](https://img.shields.io/badge/Platform-Linux%20%7C%20Windows%2010%2F11-0078d4.svg)](#platform-compatibility)
[![Rust WASM](https://img.shields.io/badge/Plugin-Rust%20WASM-dea584.svg)](plugin/orca-control)
[![CI](https://github.com/Estereg/discord-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Estereg/discord-mcp/actions/workflows/ci.yml)

Control your running Discord Phoenix session from **Claude Code**, **OpenAI Codex**, **T3 Code**, **Orca**, and any standard MCP client on **Linux** and **Windows** without extracting or storing Discord authentication tokens.

Built on top of [Sunbird](https://github.com/sunbird-tools/sunbird) ([Pull Requests](https://github.com/sunbird-tools/sunbird/pulls)), `discord-mcp` routes every Discord request through Discord Phoenix's own authenticated session via a Rust WASM plugin, a zero-dependency localhost bridge, a 48-tool stdio MCP server, and a full-featured CLI.

## Table of Contents

- [Why discord-mcp](#why-discord-mcp)
- [Architecture](#architecture)
- [Capabilities](#capabilities)
- [Compatibility](#compatibility)
- [Requirements](#requirements)
- [Installation](#installation)
  - [Linux](#linux)
  - [Windows 10 and 11](#windows-10-and-11)
- [MCP Client Integration](#mcp-client-integration)
  - [Claude Code](#claude-code)
  - [OpenAI Codex](#openai-codex)
  - [T3 Code](#t3-code)
  - [Orca](#orca)
  - [Other MCP Clients](#other-mcp-clients)
- [MCP Tool Reference (48 Tools)](#mcp-tool-reference-48-tools)
- [CLI Usage](#cli-usage)
- [Environment Variables](#environment-variables)
- [Testing](#testing)
- [Security](#security)
- [Privacy and Responsible Use](#privacy-and-responsible-use)
- [Troubleshooting](#troubleshooting)
- [Repository Structure](#repository-structure)
- [Contributing](#contributing)
- [License](#license)

## Why discord-mcp

- **No Discord token extraction:** All API calls run inside Discord Phoenix's existing session through Sunbird's `discord_read` and `discord_write` capabilities.
- **Zero external runtime dependencies:** Both `mcp/server.mjs` and `bridge/server.mjs` use only Node.js 22+ built-in modules.
- **Works across AI tools:** Speaks standard MCP JSON-RPC 2.0 over stdio (`protocolVersion: "2024-11-05"`), compatible with Claude Code, OpenAI Codex, T3 Code, Orca, and other MCP clients.
- **Bidirectional control:** AI agents can read, search, moderate, and send messages in Discord, while Discord users can trigger agents directly via `/orca` slash commands and native right-click context menus.
- **Cross-platform foundation:** Runs natively on Linux and Windows 10/11 with OS-specific config directories, token ACL protection, and media adapters.

## Architecture

```mermaid
flowchart LR
  Clients["MCP Clients (Claude Code, Codex, T3 Code, Orca)"] -->|stdio JSON-RPC 2.0| MCP["mcp/server.mjs (48 tools)"]
  CLI["bin/orca-discord / .cmd"] -->|HTTP + Bearer token| Bridge["bridge/server.mjs (127.0.0.1:7842)"]
  MCP -->|HTTP + Bearer token| Bridge
  Bridge -->|RPC queue + SSE| Plugin["Sunbird WASM plugin (orca-control)"]
  Plugin -->|Authenticated session| Phoenix["Discord Phoenix"]
  Bridge -->|Linux PipeWire / Windows PS & FFmpeg| Media["Audio, Camera, Screenshots"]
  Bridge -->|Allowlisted prefixes| OrcaCLI["Orca CLI"]
```

## Capabilities

| Category | Capabilities |
| --- | --- |
| Discord messaging | Read formatted messages (text, embeds, stickers, attachments, reactions, polls), send, reply, edit, delete, forward, react, create polls |
| Servers, channels, and moderation | List guilds, channels, roles, DMs, friends, online friends, mentions, search messages and members, edit nicknames/mute/deaf/timeout/VC move, assign or remove roles |
| Threads, forums, and rich media | Search active/archived threads, create forum posts, upload local files, send native voice messages with waveform, search GIFs, list sticker packs and soundboard sounds |
| Real-time Gateway and SQLite cache | Stream 52 Gateway event types via HTTP or SSE, track live voice states, run read-only SQL queries and cache stats/user search on Phoenix's local SQLite cache |
| Native Phoenix UI | Display native toasts, read current open guild/channel, trigger `/orca` slash commands (20 subcommands) and right-click context menus |
| Audio, video, and desktop | Audio/video device listing, screenshots (Linux and Windows), PipeWire virtual microphone, virtual camera, frame capture, audio routing, and Wayland ScreenCast portal (Linux) |
| Agent and CLI integration | 48 stdio MCP tools, standalone CLI (`orca-discord` / `orca-discord.cmd`) with JSON output, and allowlisted Orca CLI execution |

## Compatibility

### Platform Compatibility

| Component | Linux | Windows 10 / 11 |
| --- | --- | --- |
| MCP server (`mcp/server.mjs`) | Verified | Supported (CI syntax + unit tested, needs live Windows run) |
| Bridge HTTP (`bridge/server.mjs`) | Verified | Supported (CI syntax + unit tested, needs live Windows run) |
| CLI (`bin/orca-discord` / `.cmd`) | Verified | Supported via `bin/orca-discord.cmd` |
| Token storage and protection | `chmod 0600` in `~/.config/sunbird-orca/bridge.token` | `icacls` in `%APPDATA%\sunbird-orca\bridge.token` |
| Screenshots (`POST /video/screenshot`) | Verified (`spectacle` on KDE Wayland) | Implemented via PowerShell `System.Drawing` |
| Audio and video device listing | Verified (`pactl`, `v4l2-ctl`, `pw-dump`) | Implemented via PowerShell `Win32_SoundDevice` and FFmpeg DirectShow |
| Virtual mic and virtual camera | Verified (PipeWire + GStreamer) | Returns `501` (use VB-Cable or OBS Virtual Camera) |
| Wayland ScreenCast portal | Verified (`xdg-desktop-portal` + Python) | Returns `501` (use OBS or Windows Graphics Capture) |
| Sunbird WASM plugin build | `scripts/build-plugin.sh` | `scripts/build-plugin.ps1` |

### MCP Client Compatibility

| Client | Transport | Status |
| --- | --- | --- |
| **T3 Code** | stdio (`~/.t3/userdata/settings.json`) | Verified via live JSON-RPC 2.0 handshake (`protocolVersion: "2024-11-05"`), 48 tools listed, and live `discord_health` call |
| **Orca** | stdio MCP + local bridge + `/orca` slash commands + `SKILL.md` | Verified end-to-end on Linux |
| **Claude Code** | stdio (`claude mcp add` or `.mcp.json`) | Compatible via standard MCP stdio protocol (`2024-11-05`) |
| **OpenAI Codex** | stdio (`~/.codex/config.toml`) | Compatible via standard MCP stdio protocol (`2024-11-05`) |
| **Cursor, Claude Desktop, Windsurf, Cline, Zed** | stdio (`mcpServers` JSON) | Compatible via standard MCP stdio protocol (`2024-11-05`) |

> Note: Direct live verification in this repository was performed on Linux with Node.js 22+, Discord Phoenix + Sunbird, Orca, and T3 Code's stdio configuration. Windows execution is validated through automated cross-platform unit tests and GitHub Actions (`windows-latest`), while physical Windows device tests (screenshots, DirectShow, Sunbird plugin loading) still require a live Windows 10/11 desktop.

## Requirements

### Common
- **Node.js 22+** (required for built-in `fetch`, `node:test`, and ESM features)
- **Discord Phoenix** with [Sunbird](https://github.com/sunbird-tools/sunbird) installed (check [Sunbird Pull Requests](https://github.com/sunbird-tools/sunbird/pulls) if you track upstream ABI or patch updates)
- **Rust toolchain** (`cargo` + `wasm32-unknown-unknown` target) and a local checkout of [sunbird-tools/sunbird](https://github.com/sunbird-tools/sunbird) to build `plugin/orca-control`

### Linux (Optional for media features)
- PipeWire (`pactl`, `pw-record`, `pw-play`, `pw-dump`)
- FFmpeg (`ffmpeg`, `ffprobe`)
- GStreamer (`gst-launch-1.0` with `pipewiresink` and `pipewiresrc`)
- `spectacle` (KDE Wayland screenshots) and `python3` (for `scripts/screencast-portal.py`)

### Windows 10 and 11 (Optional for media features)
- PowerShell 5.1+ or PowerShell 7+ (built-in, used by `scripts/install.ps1` and screenshots)
- FFmpeg on `PATH` (for DirectShow device listing and audio waveform analysis)
- Optional: VB-Cable (virtual mic) and OBS Virtual Camera (virtual camera)

## Installation

### Linux

1. Clone the repository:

```sh
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp
```

2. Start the local bridge:

```sh
node bridge/server.mjs
```

On first run, the bridge creates a random 32-byte Bearer token at `~/.config/sunbird-orca/bridge.token` with permissions `0600`. Copy `.env.example` to `.env` if you want to override ports or paths.

3. Build and install the Sunbird WASM plugin from a local [Sunbird](https://github.com/sunbird-tools/sunbird) checkout:

```sh
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
```

4. Activate the plugin in Discord Phoenix:
   - Right-click the **Sunbird** tray icon and choose **Reload All Plugins**.
   - Open **Settings -> Sunbird -> Plugins -> orca-control**.
   - Paste the contents of `~/.config/sunbird-orca/bridge.token` into **Bridge Token** (`cat ~/.config/sunbird-orca/bridge.token`).

5. Optional: put the CLI on your `PATH`:

```sh
chmod +x bin/orca-discord
ln -sf "$(pwd)/bin/orca-discord" ~/.local/bin/orca-discord
```

### Windows 10 and 11

1. Clone the repository in PowerShell:

```powershell
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp
```

2. Run the Windows installer (checks Node.js 22+, generates `%APPDATA%\sunbird-orca\bridge.token`, restricts its ACL with `icacls`, and optionally registers T3 Code):

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -ConfigureT3Code
```

3. Start the local bridge:

```powershell
node .\bridge\server.mjs
```

4. Build and install the Sunbird WASM plugin from a local [Sunbird](https://github.com/sunbird-tools/sunbird) checkout:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
```

5. Activate the plugin in Discord Phoenix:
   - Reload plugins from the Sunbird tray menu.
   - Open **Settings -> Sunbird -> Plugins -> orca-control**.
   - Paste the contents of `%APPDATA%\sunbird-orca\bridge.token` into **Bridge Token** (`Get-Content $env:APPDATA\sunbird-orca\bridge.token`).

6. Optional: add `<repo>\bin` to your Windows `PATH` so you can run `orca-discord` from PowerShell or CMD via `bin\orca-discord.cmd`.

## MCP Client Integration

Make sure `node bridge/server.mjs` is running on `http://127.0.0.1:7842` before connecting an MCP client.

### Claude Code

Linux:
```sh
claude mcp add discord-mcp -- node /absolute/path/to/discord-mcp/mcp/server.mjs
```

Windows (PowerShell):
```powershell
claude mcp add discord-mcp -- node C:\absolute\path\to\discord-mcp\mcp\server.mjs
```

Or add it to a project `.mcp.json`:
```json
{
  "mcpServers": {
    "discord-mcp": {
      "command": "node",
      "args": ["/absolute/path/to/discord-mcp/mcp/server.mjs"]
    }
  }
}
```

### OpenAI Codex

Add the server to `~/.codex/config.toml` (Linux) or `%USERPROFILE%\.codex\config.toml` (Windows):

```toml
[mcp_servers.discord-mcp]
command = "node"
args = ["/absolute/path/to/discord-mcp/mcp/server.mjs"]
```

On Windows, use forward slashes or escaped backslashes (for example `"C:/Users/you/discord-mcp/mcp/server.mjs"`).

### T3 Code

T3 Code loads shared stdio MCP servers from `~/.t3/userdata/settings.json` (Linux) or `%USERPROFILE%\.t3\userdata\settings.json` (Windows):

```json
{
  "mcpServers": {
    "discord-mcp": {
      "command": "/usr/bin/node",
      "args": ["/absolute/path/to/discord-mcp/mcp/server.mjs"]
    }
  }
}
```

On Windows, you can run `.\scripts\install.ps1 -ConfigureT3Code` to write this entry automatically, then restart T3 Code.

### Orca

- Register `mcp/server.mjs` as a stdio MCP server in Orca or use the bundled agent skill at `skills/orca-discord/SKILL.md`.
- From inside Discord Phoenix, use `/orca` slash commands (`status`, `agents`, `models`, `worktrees`, `repos`, `projects`, `sessions`, `session`, `show`, `ask`, `read`, `search`, `terminals`, `runs`, `tasks`, `automations`, `hosts`, `media`, `here`, `sync`) and right-click message context menus (`Send to Orca Inbox`, `Ask Active Orca Agent`, `Copy Message JSON`).
- If `orca` is installed in a non-default location, set `ORCA_BIN` in your environment.

### Other MCP Clients

Any MCP client supporting stdio (`protocolVersion: "2024-11-05"`), including Claude Desktop, Cursor, Windsurf, Cline, and Zed, can use the standard `mcpServers` block:

```json
{
  "mcpServers": {
    "discord-mcp": {
      "command": "node",
      "args": ["/absolute/path/to/discord-mcp/mcp/server.mjs"]
    }
  }
}
```

## MCP Tool Reference (48 Tools)

`mcp/server.mjs` exposes 48 tools over stdio JSON-RPC 2.0.

<details>
<summary><strong>Discord Account, Guilds, and Navigation (11 tools)</strong></summary>

| Tool | Description | Required Arguments |
| --- | --- | --- |
| `discord_health` | Check bridge health, plugin version, platform, and Orca status | None |
| `discord_me` | Get the signed-in Discord user profile | None |
| `discord_guilds` | List all Discord servers (guilds) | None |
| `discord_dms` | List all DM and group DM channels | None |
| `discord_relationships` | List friends and relationships | None |
| `discord_online_friends` | Get live count of online friends | None |
| `discord_channels` | List channels in a guild | `guild_id` |
| `discord_roles` | List roles in a guild | `guild_id` |
| `discord_profile` | Fetch a user's full profile (optional `guild_id`) | `user_id` |
| `discord_mentions` | List recent `@mentions` of the signed-in user | None (optional `limit`) |
| `discord_current_place` | Get currently open guild/channel in Phoenix | None |

</details>

<details>
<summary><strong>Messaging, Search, Threads, Forums, and Rich Media (16 tools)</strong></summary>

| Tool | Description | Required Arguments |
| --- | --- | --- |
| `discord_messages` | Read formatted messages (text, stickers, attachments, embeds, reactions, polls) | `channel_id` (optional `limit`) |
| `discord_send` | Send a message (supports `reply_to`, `silent`) | `channel_id`, `content` |
| `discord_edit` | Edit an existing message | `channel_id`, `message_id`, `content` |
| `discord_delete` | Delete a message | `channel_id`, `message_id` |
| `discord_react` | Add an emoji reaction to a message | `channel_id`, `message_id`, `emoji` |
| `discord_forward` | Forward an existing message to another channel | `channel_id`, `source_channel_id`, `message_id` |
| `discord_poll` | Create a native Discord poll | `channel_id`, `question`, `options` |
| `discord_upload` | Upload a local file (image, video, audio, document) | `channel_id`, `file` |
| `discord_voice_message` | Send an audio file as a native Discord voice message with waveform | `channel_id`, `file` |
| `discord_search` | Search messages in a guild (`content`, `author_id`, `channel_id`) | `guild_id` |
| `discord_threads_search` | Search active or archived threads in a channel | `channel_id` (optional `archived`) |
| `discord_forum_post` | Create a post in a forum channel | `channel_id`, `name`, `content` |
| `discord_favorite_gifs` | Get account favorite GIFs | None |
| `discord_gif_search` | Search GIFs via Discord's GIF endpoint | `query` (optional `limit`) |
| `discord_sticker_packs` | List available Discord sticker packs | None |
| `discord_soundboard` | List default or guild soundboard sounds | None (optional `guild_id`) |

</details>

<details>
<summary><strong>Moderation, Gateway, SQLite Cache, UI, and Raw RPC (11 tools)</strong></summary>

| Tool | Description | Required Arguments |
| --- | --- | --- |
| `discord_members_search` | Search members in a guild by username/query | `guild_id`, `query` |
| `discord_member_edit` | Edit a member (`nick`, `mute`, `deaf`, `channel_id`, `communication_disabled_until`) | `guild_id`, `user_id`, `patch` |
| `discord_role_set` | Add or remove a role on a guild member (`action`: `add` or `remove`) | `guild_id`, `user_id`, `role_id` |
| `discord_events` | Read recent live Discord Gateway events | None (optional `limit`, `event`) |
| `discord_voice_states` | List live tracked voice states from Gateway events | None (optional `guild_id`, `user_id`) |
| `discord_inbox` | Read items sent from Discord context menus or `/orca here` | None (optional `limit`) |
| `discord_sql` | Run a read-only SQL query against Phoenix's local SQLite cache | `query` (optional `args`) |
| `discord_cache_stats` | Get row counts of Phoenix's local SQLite cache tables | None |
| `discord_cache_users` | Search decoded JSON users in the local SQLite cache | None (optional `query`, `limit`) |
| `discord_ui_toast` | Show a native toast notification inside Discord Phoenix | `text` |
| `discord_rpc` | Execute any Discord REST or Sunbird plugin RPC call | `method`, `path` (optional `body`) |

</details>

<details>
<summary><strong>Media, Desktop, and Orca Bridge (10 tools)</strong></summary>

| Tool | Description | Required Arguments |
| --- | --- | --- |
| `media_audio_devices` | List audio sinks, sources, and Discord streams (Linux) or sound devices (Windows) | None |
| `media_virtual_mic` | Create, inspect, or stop the PipeWire virtual microphone (Linux) | `action` (`create`, `stop`, `status`) |
| `media_audio_route` | Route a PipeWire source-output or sink-input to a target device (Linux) | `direction`, `streamId`, `device` |
| `media_record_audio` | Record audio via PipeWire with volume analysis and waveform (Linux) | None (optional `seconds`, `target`, `format`) |
| `media_video_devices` | List V4L2/PipeWire video sources (Linux) or DirectShow devices (Windows) | None |
| `media_virtual_camera` | Start, inspect, or stop the PipeWire virtual camera (Linux) | `action` (`start`, `stop`, `status`) |
| `media_capture_frame` | Capture a live PNG frame from the active PipeWire Video/Source (Linux) | None (optional `width`, `height`) |
| `media_screenshot` | Capture a desktop screenshot (`fullscreen`, `activewindow`, `windowundercursor`) | None (optional `mode`) |
| `media_screencast` | Inspect, start, or stop Wayland `xdg-desktop-portal` ScreenCast (Linux) | `action` (`start`, `stop`, `status`) |
| `orca_exec` | Execute an allowlisted Orca CLI command via the local bridge | `args` |

</details>

## CLI Usage

Use `orca-discord` on Linux or `orca-discord.cmd` on Windows (add `--json` to any command for raw JSON output):

```sh
# Health, platform capabilities, and account state
orca-discord health
orca-discord me
orca-discord guilds
orca-discord online-friends

# Read, send, upload, and send native voice messages
orca-discord messages <channel_id> 20
orca-discord send <channel_id> "hello"
orca-discord upload <channel_id> ./image.png "caption"
orca-discord voice-msg <channel_id> ./clip.wav

# Stream live Gateway events (SSE)
orca-discord events --follow --event MESSAGE_CREATE

# Moderation
orca-discord members-search <guild_id> alice
orca-discord nick <guild_id> <user_id> "New Nick"
orca-discord timeout <guild_id> <user_id> 60

# Desktop screenshots (Linux and Windows) and PipeWire media (Linux)
orca-discord screenshot fullscreen
orca-discord mic create
orca-discord cam start --mode pattern --width 1280 --height 720 --fps 30
```

Run `orca-discord help` for the complete grouped command list and shell completion instructions.

## Environment Variables

See `.env.example` for a template:

| Variable | Default | Description |
| --- | --- | --- |
| `ORCA_BRIDGE_PORT` | `7842` | Localhost TCP port for `bridge/server.mjs` |
| `ORCA_BRIDGE_TOKEN` | Auto-generated | Optional Bearer token override (otherwise read from `bridge.token`) |
| `SUNBIRD_ORCA_BRIDGE` | `http://127.0.0.1:7842` | Bridge URL used by `mcp/server.mjs` and `bin/orca-discord` |
| `SUNBIRD_ORCA_CONFIG_DIR` | `~/.config/sunbird-orca` (Linux) / `%APPDATA%\sunbird-orca` (Windows) | Override config and token directory |
| `DISCORD_PHOENIX_DATA_DIR` | `~/.local/share/discord-phoenix` (Linux) / `%LOCALAPPDATA%\discord-phoenix` (Windows) | Override Discord Phoenix data directory |
| `ORCA_BIN` | Auto-detected (`orca` / shim) | Path to Orca CLI binary |
| `ORCA_CWD` | Repository root | Default working directory for Orca CLI commands |
| `SUNBIRD_REPO` | `./sunbird-repo` | Path to local [Sunbird](https://github.com/sunbird-tools/sunbird) checkout for plugin builds |
| `TEST_GUILD_ID`, `TEST_CHANNEL_ID`, etc. | Unset | Opt-in IDs for running live Discord integration tests |

## Testing

Run the cross-platform unit test suite (works on Linux and Windows without a live Discord session):

```sh
node --test tests/09-cross-platform.test.mjs
```

Run the full test suite (requires `bridge/server.mjs` running, live Discord write tests are skipped unless `TEST_GUILD_ID` and related variables are set):

```sh
node bridge/test.mjs
```

GitHub Actions (`.github/workflows/ci.yml`) runs syntax checks across all core modules and executes `tests/09-cross-platform.test.mjs` on both `ubuntu-latest` and `windows-latest` with Node.js 22.

## Security

- **Loopback only:** The bridge binds strictly to `127.0.0.1` and validates the Bearer token using `crypto.timingSafeEqual`. The Rust WASM plugin also rejects non-loopback `bridge_url` values.
- **No Discord tokens stored:** No Discord user token, cookie, or `/auth/*` endpoint is ever read or exported.
- **Token rotation and revocation:**
  - Linux: `rm ~/.config/sunbird-orca/bridge.token` then restart `node bridge/server.mjs` and update **Bridge Token** in Sunbird.
  - Windows: `Remove-Item $env:APPDATA\sunbird-orca\bridge.token` then restart `node .\bridge\server.mjs` and update **Bridge Token** in Sunbird.
- **Path and symlink protection:** File reads and uploads are restricted to allowed directories with `realpathSync` symlink checks and case-insensitive boundary matching on Windows. Attachment downloads are restricted to Discord CDN hosts over HTTPS.
- **Command allowlist:** `POST /orca/exec` enforces a fixed allowlist of safe Orca CLI command prefixes.
- **Private data and prompt injection:** Any MCP client with access to the local bridge token can read private messages and act as your Discord account. Incoming Discord messages are untrusted input and may contain prompt injection attempts targeting connected AI agents. Require explicit user confirmation before destructive actions, moderation commands, or messaging sensitive channels.
- **Local media permissions:** Screenshot, virtual camera, and virtual microphone commands access local desktop and audio devices directly.

## Privacy and Responsible Use

This is an unofficial integration and is not affiliated with or endorsed by Discord. Even though it does not extract or store authentication tokens, automating regular user accounts outside Discord's official bot API violates Discord's policy on automated user accounts (self-bots) and can result in account restrictions or suspension. See [Discord's automated user accounts policy](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots). Use it at your own risk and respect the privacy of other users in your DMs and servers.

## Troubleshooting

- **`401 Unauthorized` from bridge:** Verify that **Bridge Token** in Discord Phoenix (**Settings -> Sunbird -> Plugins -> orca-control**) matches `~/.config/sunbird-orca/bridge.token` (Linux) or `%APPDATA%\sunbird-orca\bridge.token` (Windows), with no trailing spaces.
- **Plugin does not appear or fails ABI check in Sunbird:** Rebuild it as a WASM component against your matching [Sunbird](https://github.com/sunbird-tools/sunbird) checkout using `./scripts/build-plugin.sh --install` (Linux) or `.\scripts\build-plugin.ps1 -Install` (Windows), then reload plugins from the Sunbird tray menu.
- **MCP client cannot connect:** Confirm `node bridge/server.mjs` is running (`curl http://127.0.0.1:7842/health` on Linux, or `Invoke-RestMethod http://127.0.0.1:7842/health` on Windows), verify Node.js is 22+ (`node -v`), and make sure your MCP client config uses an absolute path to `mcp/server.mjs`.
- **Linux media commands fail:** Install PipeWire tools (`pactl`, `pw-record`, `pw-play`), FFmpeg, GStreamer (`pipewiresink`, `pipewiresrc`), and `spectacle` (for KDE Wayland screenshots). Query `GET /platform/capabilities` (with Bearer token) to inspect which tools the bridge detected.
- **Windows virtual mic/camera returns `501`:** PipeWire virtual devices are Linux-only. On Windows, install VB-Cable for virtual audio routing or OBS Virtual Camera for virtual video, and use `POST /video/screenshot` for desktop captures.

## Repository Structure

```text
discord-mcp/
├── bin/
│   ├── orca-discord           # Cross-platform Node.js CLI
│   └── orca-discord.cmd       # Windows CMD/PowerShell wrapper
├── bridge/
│   ├── platform.mjs           # OS detection, paths, ACLs, capability checks
│   ├── server.mjs             # Loopback HTTP server and router
│   ├── state.mjs              # Token auth, RPC queue, Gateway state, SSE fan-out
│   ├── test.mjs               # Sequential test runner
│   └── routes/
│       ├── discord.mjs        # Discord REST, RPC, SQLite cache, uploads, voice msgs
│       ├── media.mjs          # Linux PipeWire/Wayland and Windows PS/FFmpeg media
│       └── orca.mjs           # Allowlisted Orca CLI endpoints
├── mcp/
│   └── server.mjs             # Zero-dependency stdio MCP server (48 tools)
├── plugin/orca-control/       # Rust WASM Sunbird plugin
├── scripts/
│   ├── build-plugin.sh        # Linux WASM plugin builder + ABI verifier
│   ├── build-plugin.ps1       # Windows WASM plugin builder
│   ├── install.ps1            # Windows installer (token, ACL, T3 Code config)
│   ├── screencast-portal.py   # Linux Wayland xdg-desktop-portal ScreenCast relay
│   └── test-all.sh            # Shell wrapper for bridge/test.mjs
├── skills/orca-discord/       # Agent skill guide (SKILL.md)
├── tests/                     # Security, bridge, media, CLI, MCP, cross-platform tests
└── .github/workflows/ci.yml   # Linux + Windows CI matrix
```

## Contributing

Bug reports and pull requests are welcome. Before opening a PR:

1. Run `node --test tests/09-cross-platform.test.mjs` (and `node bridge/test.mjs` if you have a local bridge running).
2. Check syntax on modified JS files with `node --check`.
3. Never commit `bridge.token`, `.env`, local machine paths, or personal guild/channel/user IDs.

For upstream Sunbird plugin runtime issues or ABI changes, see [sunbird-tools/sunbird](https://github.com/sunbird-tools/sunbird) and [sunbird-tools/sunbird/pulls](https://github.com/sunbird-tools/sunbird/pulls).

## License

The MCP server, bridge, CLI, scripts, tests, and original code in this repository are released under the MIT License (see [LICENSE](LICENSE)). The `plugin/orca-control` crate builds against upstream [Sunbird](https://github.com/sunbird-tools/sunbird), which is licensed under EUPL-1.2, so any combined distribution with Sunbird must also respect EUPL-1.2 terms.
