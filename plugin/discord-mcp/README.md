# `discord-mcp` Sunbird Plugin

Rust WASM plugin connecting Discord Phoenix (via Sunbird's `sunbird:plugin@0.1.0` component ABI) to the local `discord-mcp` loopback bridge (`http://127.0.0.1:7842`).

## Grants

- `http`: restricted strictly to loopback URLs (`http://127.0.0.1` and `http://localhost`) in `bridge_request`.
- `discord_read` / `discord_write`: runs Discord API requests through the active Phoenix session without reading or exporting credentials.
- `gateway`: subscribes to live Discord Gateway dispatch events and serves read-only `stores::sql` queries against Phoenix's local SQLite cache.

## Features

- Native Discord Settings page with global language selection (35 full native UI language packs plus 178 living languages for AI output), instant language search modal, provider picker (19 official CLI and Desktop tools plus custom executables), model override, and individual hover button switches.
- One-click hover actions on other users' messages (`Translate`, `Summarize`, `Ask AI`) that render non-destructive Markdown blockquotes inline below the original message.
- Internal AI prompts remain strictly in English while instructing the selected AI tool to write its response in the globally configured language.
- `/orca` slash command with 20 subcommands and context menu actions for messages, users, channels, and guilds.
- 52 Gateway event subscriptions with full JSON payloads (optional lightweight `PRESENCE_UPDATE`), `stores::sql` with BLOB decoding, and native client RPC hooks (`HOST_INFO`, `CURRENT_PLACE`, `TOAST`, `NOTIFY`, `CLIPBOARD_COPY`, `OPEN_URL`, `INSERT_COMPOSER`, `MARK_READ`, `GAME_ACTIVITY`, `THEMES`, `FONTS`, `TWEAKS`).

## Security

- Rejects any non-loopback `bridge_url`.
- Sends `bridge_token` via `Authorization: Bearer` (stored as a secret setting).
- Never reads or exports Discord authentication tokens, cookies, or `/auth/*` endpoints.
