---
name: discord-mcp
description: Control Discord Phoenix via the pure-Rust discord-mcp bridge, the 303-tool stdio or Streamable HTTP MCP server, CLI, and Sunbird WASM plugin without extracting Discord authentication tokens.
---

# `discord-mcp`

The local loopback bridge runs on `http://127.0.0.1:7842` (via `discord-mcp bridge`), authenticated with a 256-bit Bearer token stored at `~/.config/sunbird-orca/bridge.token` on Linux/macOS (`0600`) or `%APPDATA%\sunbird-orca\bridge.token` on Windows (owner-only ACL). It communicates with the `discord-mcp.wasm` Sunbird plugin running inside Discord Phoenix without touching Discord tokens.

The plugin works automatically on **both** official [`sunbird-tools/sunbird`](https://github.com/sunbird-tools/sunbird) (floating AI workspace, Send button, clickable link/image pills) and the enhanced fork [`Estereg/sunbird`](https://github.com/Estereg/sunbird) (right-docked resizable sidebar, bare `Enter` submit, GPUI mouse occlusion, native `discord://` handoff, and composer theme sync, pending [PR #1181](https://github.com/sunbird-tools/sunbird/pull/1181)).

## Interfaces

All modes live in a single Rust binary (`discord-mcp`):

- `discord-mcp bridge`: runs the loopback HTTP/SSE server and local AI runner.
- `discord-mcp mcp [--toolset <csv>] [--compact-schemas]`: runs the stdio JSON-RPC 2.0 MCP server (use `--toolset core` for 18 essential daily tools to reduce agent context usage).
- `discord-mcp mcp-http [--toolset ...] [--compact-schemas]`: runs the authenticated Streamable HTTP MCP server on loopback (`MCP_HTTP_BEARER_TOKEN` is required).
- `discord-mcp cli <command>`: runs direct commands against the local bridge.
- `discord-mcp doctor`: prints a JSON diagnostic report of config, bridge health, detected Sunbird runtime capabilities (official vs fork), and media tools.

## Common CLI Commands

- Account and discovery: `discord-mcp cli health`, `capabilities`, `me`, `guilds`, `dms`, `online-friends`, `channels <guild_id>`, `messages <channel_id> [limit]`
- Messaging and inline notes: `discord-mcp cli send <channel_id> <text...>`, `note <message_id> <text...>`, `toast <text...>`
- Live state and AI: `discord-mcp cli events`, `voice-states`, `ai-providers`, `ai-tasks`, `scan <query> [limit]`
- Desktop media: `discord-mcp cli screenshot [fullscreen|activewindow|windowundercursor]`, `audio-devices`, `video-devices`

## DM Calls

`phoenix_start_dm_call` rings a real person. Call it only when the user asked for that call, then:

1. Poll `phoenix_dm_call_status` with the returned `channel_id` until `connected`, or until a final state (`ended`, `declined`, `no_answer`, `failed`).
2. Play audio with `media_play_to_call` (`file` or `text`).
3. Always finish with `phoenix_end_dm_call`.

To only leave a message, pass `text` or `file` and `hang_up_after: true` to `phoenix_start_dm_call`, and poll until a final state.

Do not retry a call that was declined or not answered unless the user asks. A 403 means the account or recipient is not configured: report it, do not work around it. Setup: `docs/sunbird-and-plugin.md`.
