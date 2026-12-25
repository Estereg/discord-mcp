# `discord-mcp` Sunbird Plugin

Rust WASM plugin connecting Discord Phoenix (via Sunbird's `sunbird:plugin@0.1.0` component ABI) to the local `discord-mcp` loopback bridge (`http://127.0.0.1:7842`).

## Grants

- `http`: restricted to loopback URLs (`http://127.0.0.1` and `http://localhost`) in `bridge_request`.
- `discord_read` / `discord_write`: runs Discord API requests through the active Phoenix session without reading or exporting credentials.
- `gateway`: subscribes to live Discord Gateway dispatch events and serves read-only `stores::sql` queries against Phoenix's local SQLite cache.

## Features

- Native Discord Settings page localized in **36 UI language packs** with a searchable Language picker (**178 living languages** for AI output), provider selector (18 built-in adapters plus `Auto` and `Custom`), model override, channel digest message limit (25, 50, or 100), excluded channel IDs enforced across both Channel Digest and message AI actions, individual hover button switches, Custom Executable modal, validated loopback Bridge URL, masked Bridge Token (`settings::Kind::Secret`), live Bridge Status dialog, and Gateway sync toggle.
- One-click hover actions on other users' messages (`Translate`, `Summarize`, `Ask AI`) and message context menu (`AI`) rendering non-destructive Markdown blockquotes inline below the original message.
- One-click channel context menu action (**AI: Channel Digest**) that summarizes up to 100 recent messages into a copyable native dialog. Works in read-only channels with no slash commands.
- Internal AI prompts remain strictly in English while instructing the selected AI provider to respond in the globally configured language.
- 52 Gateway event subscriptions with full JSON payloads (lightweight `status` payload for `PRESENCE_UPDATE` and `SESSIONS_REPLACE`), `stores::sql` with BLOB decoding, and client RPC hooks (`HOST_INFO`, `CURRENT_PLACE`, `TOAST`, `NOTIFY`, `COPY`, `OPEN_URL`, `INSERT_COMPOSER`, `MARK_READ`, `GAME_ACTIVITY`, `THEMES`, `APPLY_THEME`, `THEME_CSS`, `CLEAR_THEME`, `FONTS`, `SET_FONTS`, `TWEAK_TAKE`, `TWEAK_CLEAR`, `FIND_MESSAGE`, `SQL`, `SHOW_MESSAGE_NOTE`, `CLEAR_MESSAGE_NOTE`, `ONLINE_FRIENDS`, `FAVORITE_GIFS`).

## Security

- Rejects any non-loopback `bridge_url`, including authority-spoofed URLs, and reverts invalid URLs immediately in Settings.
- Stores `bridge_token` in Sunbird's masked `Secret` setting (scrubbed from plugin logs, with automatic migration from legacy plugin storage) and sends it via `Authorization: Bearer`.
- Never reads or exports Discord authentication tokens, cookies, or `/auth/*` endpoints.
