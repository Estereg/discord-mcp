# sunbird-orca

A local bridge, CLI, MCP server, and Sunbird plugin that connect Discord Phoenix to Orca AI agents on Linux.

It lets you talk to Orca agents from Discord slash commands, and lets Orca (or any MCP client like T3 Code) read and act on your running Discord Phoenix session without touching or extracting Discord auth tokens.

## What is inside

- `plugin/orca-control/` Rust WASM plugin for Sunbird. Adds `/orca` slash commands, right-click context menus, Gateway event forwarding, SQLite cache reads, and native client RPCs.
- `bridge/` Zero-dependency Node.js HTTP server bound to `127.0.0.1:7842` with a local Bearer token. Handles Discord RPC queueing, file uploads, voice messages, SSE event streaming, PipeWire virtual mic/camera control, and allowlisted Orca CLI calls.
- `bin/orca-discord` Command-line tool covering Discord, PipeWire media, and Orca bridge commands, with JSON output, `--help`, and bash/zsh completions.
- `mcp/server.mjs` Zero-dependency stdio MCP server exposing 48 tools for Orca, T3 Code, or other MCP clients.
- `scripts/screencast-portal.py` Optional Wayland `xdg-desktop-portal` ScreenCast relay into the PipeWire virtual camera.
- `skills/orca-discord/SKILL.md` Agent skill guide describing the CLI and MCP surface.
- `tests/` Automated security, bridge, media, CLI, MCP, and optional live Discord tests.

## Requirements

- Linux with Node.js 22+
- Discord Phoenix with Sunbird installed
- Orca CLI (`orca`) if you want the agent management endpoints
- Optional for media commands: PipeWire (`pactl`, `pw-record`, `pw-play`), FFmpeg, GStreamer (`pipewiresink`/`pipewiresrc`), and `spectacle` on KDE Wayland

## Setup

1. Clone this repository.
2. Start the bridge:

```sh
node bridge/server.mjs
```

On first run it generates a random 32-byte Bearer token at `~/.config/sunbird-orca/bridge.token` with mode `0600`. You can also copy `.env.example` to `.env` if you want to override ports or paths.

3. Build and install the Sunbird plugin from a Sunbird checkout:

```sh
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
```

4. Reload plugins in Discord Phoenix from the Sunbird tray menu, then open **Settings -> Sunbird -> Plugins -> orca-control** and paste the contents of `~/.config/sunbird-orca/bridge.token` into **Bridge Token**.

5. Optional: put the CLI on your `PATH`:

```sh
chmod +x bin/orca-discord
ln -sf "$(pwd)/bin/orca-discord" ~/.local/bin/orca-discord
```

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

Live Discord write tests are skipped unless you set `TEST_GUILD_ID` (and the other `TEST_*` variables from `.env.example`).

## MCP setup

Add the stdio server to your MCP client config (for example `~/.t3/userdata/settings.json` for T3 Code):

```json
{
  "mcpServers": {
    "sunbird-orca-discord": {
      "command": "node",
      "args": ["/absolute/path/to/sunbird-orca/mcp/server.mjs"]
    }
  }
}
```

## Security notes

- The bridge only listens on `127.0.0.1` and checks the Bearer token with `crypto.timingSafeEqual`.
- File reads and writes are restricted to allowed directories with symlink checks, and attachment downloads are restricted to Discord CDN hosts over HTTPS.
- `POST /orca/exec` enforces a fixed command prefix allowlist.
- No Discord user token is read or stored anywhere. All Discord requests run through Phoenix's own authenticated session via Sunbird.

## License

The bridge, CLI, MCP server, scripts, and tests in this repository are released under the MIT License (see `LICENSE`). The `plugin/orca-control` crate builds against upstream Sunbird, which is licensed under EUPL-1.2.
