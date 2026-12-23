# `orca-control`

Bidirectional bridge plugin connecting Discord Phoenix (via Sunbird's `sunbird:plugin@0.1.0` WASM Component ABI) with a local loopback Orca AI agent bridge (`http://127.0.0.1:7842`).

## Grants

- `http`: restricted strictly to loopback URLs (`http://127.0.0.1` / `http://localhost`) in `bridge_request`.
- `discord_read` / `discord_write`: executes Discord API calls through Phoenix's own authenticated session without accessing credentials.
- `gateway`: subscribes to Discord Gateway dispatch events and serves read-only `stores::sql` queries over Phoenix's local SQLite cache.

## Features

- `/orca` slash command with 20 subcommands (`status`, `agents`, `models`, `worktrees`, `repos`, `projects`, `sessions`, `session`, `show`, `ask`, `read`, `search`, `terminals`, `runs`, `tasks`, `automations`, `hosts`, `media`, `here`, `sync`).
- Native context menu actions on messages (`Send to Orca Inbox`, `Ask Active Orca Agent`, `Copy Message JSON`), users, channels, and guilds.
- 52 Gateway event subscriptions with full JSON payloads (lightweight `PRESENCE_UPDATE`), configurable via settings.
- `stores::sql` with base64 + UTF-8 BLOB decoding, plus `stores::find_message`.
- Native client RPC hooks (`HOST_INFO`, `CURRENT_PLACE`, `TOAST`, `NOTIFY`, `CLIPBOARD_COPY`, `OPEN_URL`, `INSERT_COMPOSER`, `MARK_READ`, `GAME_ACTIVITY`, `THEMES`, `FONTS`, `TWEAKS`).
- Account switching notification via `account_switched`.
- UTF-8-safe truncation, JSON-serialized `storage::set`, full URL percent-encoding, and 1s backoff when the local bridge is offline.

## Security

- Rejects non-loopback `bridge_url` values.
- Sends `bridge_token` via `Authorization: Bearer` (marked `secret` in `Options`).
- Never reads or exports Discord authentication tokens, cookies, or `/auth/*` endpoints.

## Tests

- Sunbird harness scenarios: `crates/plugin-harness/tests/plugins/orca_control.rs`.
