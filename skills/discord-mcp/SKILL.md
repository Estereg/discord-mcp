---
name: discord-mcp
description: Control the local Discord Phoenix client through the pure-Rust discord-mcp bridge, 46-tool stdio MCP server, CLI, and Sunbird WASM plugin without extracting Discord authentication tokens.
---

# `discord-mcp`

The local loopback bridge runs on `http://127.0.0.1:7842` (via `discord-mcp bridge`), authenticated with a 256-bit Bearer token stored at `~/.config/sunbird-orca/bridge.token` on Linux (`0600`) or `%APPDATA%\sunbird-orca\bridge.token` on Windows (owner-only ACL). It communicates with the `discord-mcp.wasm` Sunbird plugin running inside Discord Phoenix without touching Discord tokens.

## Interfaces

All modes live in a single Rust binary (`discord-mcp`):

- `discord-mcp bridge`: runs the loopback HTTP/SSE server and local AI runner.
- `discord-mcp mcp`: runs the stdio JSON-RPC 2.0 MCP server (`protocolVersion: "2024-11-05"`) exposing 46 tools, 3 resources, and 2 prompts.
- `discord-mcp cli <command>`: runs direct commands against the local bridge.

## Common CLI Commands

- Account and discovery: `discord-mcp cli health`, `capabilities`, `me`, `guilds`, `dms`, `online-friends`, `channels <guild_id>`, `messages <channel_id> [limit]`
- Messaging and inline notes: `discord-mcp cli send <channel_id> <text...>`, `note <message_id> <text...>`, `toast <text...>`
- Live state and AI: `discord-mcp cli events`, `voice-states`, `ai-providers`, `ai-tasks`, `scan <query> [limit]`
- Desktop media: `discord-mcp cli screenshot [fullscreen|activewindow|windowundercursor]`, `audio-devices`, `video-devices`
