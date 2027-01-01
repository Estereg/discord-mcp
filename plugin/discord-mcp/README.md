# `discord-mcp` Sunbird Plugin

Rust WebAssembly plugin connecting Discord Phoenix (via Sunbird's `sunbird:plugin@0.1.0` component ABI) to the local `discord-mcp` loopback bridge (`http://127.0.0.1:7842`).

## Runtime Compatibility

`discord-mcp.wasm` targets the upstream `sunbird:plugin@0.1.0` WIT ABI (21 verified interfaces) and runs automatically on both official [`sunbird-tools/sunbird`](https://github.com/sunbird-tools/sunbird) and [`Estereg/sunbird`](https://github.com/Estereg/sunbird) (pending [PR #1181](https://github.com/sunbird-tools/sunbird/pull/1181)). Runtime capabilities are detected at startup with no manual switch.

Build and install against either Sunbird checkout:

```bash
# Linux / macOS
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
```

```powershell
# Windows (PowerShell)
.\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
```

The scripts turn on the `dm-calls` feature when that checkout has `start-call`. See [DM Calls](../../docs/sunbird-and-plugin.md#dm-calls).

For the full Official vs Fork feature comparison, fork loader build instructions, and troubleshooting, see [docs/sunbird-and-plugin.md](../../docs/sunbird-and-plugin.md).

## Capabilities

- **AI Assistant Panel (`Ctrl+Shift+A` or composer button):** Per-channel and global persistent history, 13 bilingual slash commands, live `@user`, `@&role`, and `#channel` autocomplete, local file picker attachments, read-only `discord-query` blocks, and user-confirmed `discord-action` execution.
- **Channel Digest:** Summarizes 25, 50, or 100 recent usable messages in any channel or DM (including read-only channels). Browse with **Summary**, **Topics**, and **Attachments** tabs, copy the active view, or ask a follow-up question without overwriting your draft.
- **Inline Message Actions:** One-click `Translate`, `Summarize`, and `Ask AI` hover actions plus message context menu rendering non-destructive Markdown blockquotes inline.
- **Native Discord Settings:** 36 UI language packs, separate **Plugin Language** (default `en`) and **Translation Language** (default `es`) pickers spanning 178 living languages, 21 built-in AI providers plus custom executables, excluded channel IDs, and masked secret storage.
- **Client Bridge Surface:** 63 client RPC hooks (covering all 57 `phoenix_*` ABI tools plus 6 core `discord_*` hooks), 60 Gateway event subscriptions, and read-only `stores::sql` cache queries with BLOB decoding.

## Grants and Security

- `http`: restricted strictly to loopback URLs (`http://127.0.0.1` and `http://localhost`). Non-loopback URLs are rejected and reverted immediately in Settings.
- `discord_read` / `discord_write`: executes requests through the active Phoenix session without reading or exporting Discord authentication tokens, cookies, or `/auth/*` endpoints.
- `gateway`: subscribes to live Gateway dispatch events and serves read-only `stores::sql` queries.
- `bridge_token`: stored in Sunbird's masked `settings::Kind::Secret` (scrubbed from logs) and sent via `Authorization: Bearer`.
