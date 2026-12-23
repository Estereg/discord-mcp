# discord-mcp

A local MCP server, bridge, CLI, and Sunbird plugin for controlling Discord Phoenix on Linux.

It exposes your running Discord Phoenix session to MCP clients like T3 Code and Orca (48 stdio tools) without reading or extracting Discord auth tokens. All Discord requests go through Phoenix's own authenticated session via Sunbird.

## What is inside

- `mcp/server.mjs` Zero-dependency stdio MCP server (protocol `2024-11-05`) with 48 tools for Discord, PipeWire media, and Orca bridge calls.
- `bridge/` Zero-dependency Node.js HTTP server bound to `127.0.0.1:7842` with a local Bearer token. Handles Discord RPC queueing, file uploads, voice messages, SSE event streaming, PipeWire virtual mic and camera control, and allowlisted Orca CLI calls.
- `plugin/orca-control/` Rust WASM plugin for Sunbird. Adds `/orca` slash commands, right-click context menus, Gateway event forwarding, SQLite cache reads, and native client RPCs.
- `bin/orca-discord` Command-line tool covering the same Discord, PipeWire media, and Orca bridge commands, with JSON output, `--help`, and bash/zsh completions.
- `scripts/screencast-portal.py` Optional Wayland `xdg-desktop-portal` ScreenCast relay into the PipeWire virtual camera.
- `skills/orca-discord/SKILL.md` Agent skill guide describing the CLI and MCP surface.
- `tests/` Automated security, bridge, media, CLI, MCP, and optional live Discord tests.

## Requirements

- Linux with Node.js 22+
- Discord Phoenix with Sunbird installed
- Optional: Orca CLI (`orca`) for the Orca management endpoints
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

## Security notes

- The bridge only listens on `127.0.0.1` and checks the Bearer token with `crypto.timingSafeEqual`.
- File reads and writes are restricted to allowed directories with symlink checks, and attachment downloads are restricted to Discord CDN hosts over HTTPS.
- `POST /orca/exec` enforces a fixed command prefix allowlist.
- No Discord user token is read or stored anywhere. All Discord requests run through Phoenix's own authenticated session via Sunbird.

## License

The MCP server, bridge, CLI, scripts, and tests in this repository are released under the MIT License (see `LICENSE`). The `plugin/orca-control` crate builds against upstream Sunbird, which is licensed under EUPL-1.2.
