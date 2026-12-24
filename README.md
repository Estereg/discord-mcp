# discord-mcp

Control your running Discord Phoenix session through MCP, CLI, and AI agents on Linux without extracting or storing Discord authentication tokens.

It exposes Discord Phoenix to MCP clients like T3 Code and Orca (48 stdio tools). All Discord requests run through Phoenix's own authenticated session via Sunbird.

## Architecture

```mermaid
flowchart LR
  C["MCP Clients (T3 Code, Orca)"] -->|stdio JSON-RPC| M["mcp/server.mjs (48 tools)"]
  CLI["bin/orca-discord CLI"] -->|HTTP + Bearer token| B["bridge/server.mjs (127.0.0.1:7842)"]
  M -->|HTTP + Bearer token| B
  B -->|RPC queue + SSE| P["Sunbird WASM plugin (orca-control)"]
  P -->|Authenticated session| D["Discord Phoenix"]
  B -->|pactl / pw-* / GStreamer| PW["PipeWire (mic, cam, screen)"]
  B -->|Allowlisted prefixes| O["Orca CLI"]
```

## Capabilities

| Category | Capabilities |
| --- | --- |
| Discord | Messages, guilds, channels, friends, account state |
| Attachments | Uploads, downloads, voice messages |
| Gateway | Real-time events, SSE streaming |
| Media | Virtual microphone, virtual camera |
| Desktop | Screenshots, Wayland screencasting |
| Orca | Allowlisted CLI operations |
| Integration | MCP (48 tools for T3 Code and Orca), CLI, Sunbird slash commands |

## What is inside

- `mcp/server.mjs` Zero-dependency stdio MCP server (protocol `2024-11-05`) with 48 tools for Discord, media, and bridge calls, compatible with T3 Code and Orca.
- `bridge/` Zero-dependency Node.js HTTP server bound to `127.0.0.1:7842` with a local Bearer token. Handles Discord RPC queueing, file uploads, voice messages, SSE event streaming, PipeWire virtual mic and camera control, and allowlisted Orca CLI calls.
- `plugin/orca-control/` Rust WASM plugin for Sunbird. Adds `/orca` slash commands, right-click context menus, Gateway event forwarding, SQLite cache reads, and native client RPCs.
- `bin/orca-discord` Command-line tool covering the same Discord, media, and bridge commands used by T3 Code and Orca, with JSON output, `--help`, and bash/zsh completions.
- `scripts/screencast-portal.py` Optional Wayland `xdg-desktop-portal` ScreenCast relay into the PipeWire virtual camera.
- `skills/orca-discord/SKILL.md` Agent skill guide describing the CLI and MCP surface.
- `tests/` Automated security, bridge, media, CLI, MCP, and optional live Discord tests.

## Requirements

- Linux with Node.js 22+
- Discord Phoenix with Sunbird installed
- Optional: T3 Code (`~/.t3/userdata/settings.json`) and/or Orca CLI (`orca`) for MCP and agent integration
- Optional for media commands: PipeWire (`pactl`, `pw-record`, `pw-play`), FFmpeg, GStreamer (`pipewiresink` and `pipewiresrc`), and `spectacle` on KDE Wayland

## Setup

1. Clone this repository:

```sh
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp
```

2. Start the local bridge:

```sh
node bridge/server.mjs
```

On first run it generates a random 32-byte Bearer token at `~/.config/sunbird-orca/bridge.token` with mode `0600`. Copy `.env.example` to `.env` if you want to override ports or paths.

3. Build and install the Sunbird plugin from a Sunbird checkout:

```sh
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
```

4. Reload plugins in Discord Phoenix from the Sunbird tray menu. Then open **Settings -> Sunbird -> Plugins -> orca-control** and paste the contents of `~/.config/sunbird-orca/bridge.token` into **Bridge Token**.

5. Optional: put the CLI on your `PATH`:

```sh
chmod +x bin/orca-discord
ln -sf "$(pwd)/bin/orca-discord" ~/.local/bin/orca-discord
```

## T3 Code integration

T3 Code loads shared stdio MCP servers from `mcpServers` in `~/.t3/userdata/settings.json`:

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

Restart T3 Code after editing the file. The server uses standard MCP JSON-RPC 2.0 over stdio (`initialize`, `tools/list`, `tools/call`) with `protocolVersion: "2024-11-05"`.

## Usage

Check health and account state:

```sh
orca-discord health
orca-discord me
orca-discord guilds
orca-discord online-friends
```

Read and send messages:

```sh
orca-discord messages <channel_id> 20
orca-discord send <channel_id> "hello"
orca-discord upload <channel_id> ./image.png "caption"
orca-discord voice-msg <channel_id> ./clip.wav
```

Stream live Gateway events:

```sh
orca-discord events --follow --event MESSAGE_CREATE
```

Manage the PipeWire virtual microphone and camera:

```sh
orca-discord mic create
orca-discord cam start --mode pattern --width 1280 --height 720 --fps 30
orca-discord screenshot fullscreen
```

Run tests:

```sh
node bridge/test.mjs
```

Live Discord write tests are skipped unless you set `TEST_GUILD_ID` and the other `TEST_*` variables from `.env.example`.

## Security

- The bridge only listens on `127.0.0.1` and checks the Bearer token with `crypto.timingSafeEqual`.
- To rotate or revoke the token, delete `~/.config/sunbird-orca/bridge.token`, restart `node bridge/server.mjs` to generate a new one, and update **Bridge Token** in the Sunbird plugin settings.
- File reads and writes are restricted to allowed directories with symlink checks, and attachment downloads are restricted to Discord CDN hosts over HTTPS.
- `POST /orca/exec` enforces a fixed command prefix allowlist.
- No Discord user token is read or stored anywhere. All Discord requests run through Phoenix's own authenticated session via Sunbird.
- Any MCP client with access to the local bridge token can read private messages and act as your Discord account. Only enable this server for trusted agents.
- Incoming Discord messages are untrusted input and may contain prompt injection attempts targeting connected AI agents. Require user confirmation before destructive actions, moderation commands, or sending messages to sensitive channels.
- Screenshot, virtual camera, and virtual microphone commands access local desktop and PipeWire devices directly.

## Privacy and responsible use

This is an unofficial integration and is not affiliated with or endorsed by Discord. Even though it does not extract or store authentication tokens, automating regular user accounts outside Discord's official bot API violates Discord's policy on automated user accounts (self-bots) and can result in account restrictions or suspension. See [Discord's automated user accounts policy](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots). Use it at your own risk and respect the privacy of other users in your DMs and servers.

## Troubleshooting

- **Bridge returns `401 Unauthorized`:** Check that the **Bridge Token** in Sunbird matches `~/.config/sunbird-orca/bridge.token`.
- **Plugin does not appear in Sunbird:** Make sure it was built as a WASM component using `./scripts/build-plugin.sh --install` and reload plugins from the Sunbird tray menu.
- **MCP client cannot connect:** Confirm `node bridge/server.mjs` is running on `127.0.0.1:7842` and that your MCP config points to an absolute path for `mcp/server.mjs`.
- **Media commands fail:** Check that PipeWire (`pactl`, `pw-record`, `pw-play`), FFmpeg, and GStreamer plugins are installed for your desktop session.

## Compatibility

| Component | Linux | Windows 10 / 11 |
| --- | --- | --- |
| MCP server (`mcp/server.mjs`) | Verified | Supported (needs live Windows run) |
| Bridge HTTP (`bridge/server.mjs`) | Verified | Supported (needs live Windows run) |
| CLI (`bin/orca-discord` / `.cmd`) | Verified | Supported via `orca-discord.cmd` |
| Token storage & ACL | `0600` in `~/.config/sunbird-orca` | `icacls` in `%APPDATA%\sunbird-orca` |
| Screenshots (`/video/screenshot`) | `spectacle` (KDE Wayland) | PowerShell `System.Drawing` |
| Audio/video device listing | `pactl` / `v4l2-ctl` / `pw-dump` | PowerShell / FFmpeg DirectShow |
| Virtual mic & camera creation | PipeWire / GStreamer | Returns `501` (use VB-Cable / OBS) |
| Wayland ScreenCast portal | `xdg-desktop-portal` + Python | Returns `501` (use OBS / WGC) |
| Sunbird WASM plugin | `scripts/build-plugin.sh` | `scripts/build-plugin.ps1` |

- T3 Code stdio MCP compatibility has been verified on Linux via JSON-RPC 2.0 handshake (`protocolVersion: "2024-11-05"`), tool listing (48 tools), and a live `discord_health` call.
- On Windows, run `powershell -ExecutionPolicy Bypass -File .\scripts\install.ps1 -ConfigureT3Code` to create the config directory, generate and protect `bridge.token`, and optionally register `discord-mcp` in T3 Code.
- A GitHub Actions matrix (`.github/workflows/ci.yml`) runs syntax checks and `tests/09-cross-platform.test.mjs` on both `ubuntu-latest` and `windows-latest`.

## Contributing

Bug reports and pull requests are welcome. Run `node bridge/test.mjs` before submitting changes, and avoid committing tokens, local paths, or personal server/user IDs.

## License

The MCP server, bridge, CLI, scripts, tests, and original code in this repository are released under the MIT License (see `LICENSE`). The `plugin/orca-control` crate builds against upstream Sunbird, which is licensed under EUPL-1.2, so any combined distribution with Sunbird must also respect EUPL-1.2 terms.
