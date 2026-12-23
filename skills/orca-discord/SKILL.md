---
name: orca-discord
description: Control the user's local Discord Phoenix client (via Sunbird orca-control plugin), PipeWire virtual mic/camera, Wayland screenshots/ScreenCast, and the sunbird-orca-bridge. Use whenever the user asks to read/send Discord messages, search servers/members, upload files/voice messages, moderate members/roles, inspect SQLite cache/Gateway events, or manage PipeWire virtual audio/video devices.
---

# Orca ↔ Discord Phoenix (`sunbird-orca`)

The local loopback bridge runs on `http://127.0.0.1:7842` (managed by `systemctl --user status sunbird-orca-bridge.service`), authenticated via `~/.config/sunbird-orca/bridge.token` (`0600`). It talks to the `orca-control` WASM plugin inside Discord Phoenix via Sunbird without touching Discord auth tokens.

## Preferred Interface: `orca-discord` CLI

Installed at `~/.local/bin/orca-discord` (add `--json` to any command for raw structured output):

- **Account & Discovery:** `orca-discord health`, `capabilities`, `state`, `me`, `guilds`, `dms`, `relationships`, `online-friends`, `gifs`, `profile <uid> [gid]`, `channels <gid>`, `roles <gid>`
- **Messages & Media:**
  - `orca-discord messages <cid> [limit]` (shows text, stickers, attachments, embeds, reactions, polls, replies)
  - `orca-discord send <cid> <text>` (`--reply <mid>`, `--silent`)
  - `orca-discord dm <username|uid> <text>`
  - `orca-discord edit <cid> <mid> <text>` | `delete <cid> <mid>` | `react <cid> <mid> <emoji>` | `unreact <cid> <mid> <emoji>`
  - `orca-discord pin <cid> <mid>` | `unpin <cid> <mid>` | `pins <cid>` | `typing <cid>` | `ack <cid> <mid>`
  - `orca-discord upload <cid> <file> [caption]` (real GCS presigned upload)
  - `orca-discord voice-msg <cid> <audio_file>` (transcodes to OGG/Opus + waveform + `flags=8192`)
  - `orca-discord snap <cid> [caption]` (Wayland screenshot + upload)
  - `orca-discord download <cdn_url>` (downloads from `cdn.discordapp.com` / `media.discordapp.net`)
- **Search & Cache:** `orca-discord search <gid> <query>`, `members-search <gid> <query>`, `sql <query>`, `tables`, `events [limit] [--event NAME] [--follow]`, `voice-states [gid]`, `inbox`
- **Moderation & Roles:** `orca-discord mute <gid> <uid> [true|false]`, `deafen <gid> <uid> [true|false]`, `nick <gid> <uid> <nick>`, `timeout <gid> <uid> <sec|off>`, `move-vc <gid> <uid> <cid|null>`, `role <gid> <uid> <rid> [add|remove]`
- **Native Sunbird UI (v1.0.0+):** `orca-discord host-info`, `place`, `toast <text>`, `notify <title> <body>`, `copy <text>`, `composer <text>`, `themes`, `fonts`
- **PipeWire Audio & Video:** `orca-discord audio-devices`, `mic create|stop|status|play <file>|tone <hz> [sec]`, `record [sec] [wav|ogg] [target]`, `video-devices`, `cam start [pattern|text|image|video|screen|window] | stop | status`, `capture-frame`, `screenshot [fullscreen|activewindow]`, `screencast start|stop|status`
- **Raw RPC:** `orca-discord rpc <METHOD> <PATH> [JSON_BODY]`

## MCP Server

A zero-dependency JSON-RPC 2.0 stdio MCP server is also available at `mcp/server.mjs` with 48 tools.
