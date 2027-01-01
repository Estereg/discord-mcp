# Architecture

`discord-mcp` is a pure-Rust workspace built exclusively for **Discord Phoenix + Sunbird**, consisting of a single host binary (`crates/discord-mcp-host`) and a Sunbird WebAssembly plugin (`plugin/discord-mcp`).

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/architecture-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/architecture-light.svg">
    <img alt="discord-mcp Discord Phoenix and Sunbird architecture" src="assets/architecture-dark.svg" width="100%">
  </picture>
</p>

## Subcommands

All host modes run from the same `discord-mcp` binary:

| Command | Bind / Transport | Responsibility |
| :--- | :--- | :--- |
| `discord-mcp bridge` | `127.0.0.1:7842` (HTTP + SSE) | Authenticated loopback bridge for `discord-mcp.wasm`, local AI provider execution, chat/digest persistence, and local media capture. |
| `discord-mcp mcp [options]` | `stdin` / `stdout` (JSON-RPC 2.0) | Primary MCP server supporting protocol versions `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05`. |
| `discord-mcp mcp-http [options]` | `127.0.0.1:7843` (HTTP + SSE) | Streamable HTTP MCP server with `MCP-Session-Id` and live `discord://phoenix/events` subscriptions. |
| `discord-mcp cli <command>` | Loopback HTTP to `bridge` | Direct shell client against the local bridge. |
| `discord-mcp doctor` | Local diagnostics | Reports config paths, bridge health, detected Sunbird runtime capabilities, and media tools. |

## Host Crate Layout (`crates/discord-mcp-host/src/`)

```text
crates/discord-mcp-host/src/
├── main.rs                    # CLI argument parsing and subcommand dispatch
├── cli.rs                     # Direct bridge CLI subcommands and `doctor` report
├── platform/                  # OS paths, secret file I/O, CSPRNG, HTTP, SSRF net filter, SQL check, Sunbird probe
├── mcp/                       # Stdio transport, JSON-RPC lifecycle, cached 303-tool catalog, toolset filtering
├── mcp_http/                  # Streamable HTTP + SSE server and session auth
├── phoenix_client/            # Phoenix tool schemas, validation, and RPC/REST/user-client dispatchers
├── bridge/                    # Loopback HTTP/SSE server, security middleware, AI task lifecycle, media, Discord proxy
├── ai_runner/                 # Local AI CLI and desktop provider adapters, attachments, and subprocess timeouts
├── speech.rs                  # Local TTS command runner for spoken call messages
├── discord_reads.rs           # Shared Phoenix read/write Discord route definitions
├── expressions.rs             # Guild emoji and sticker upload validation helpers
└── resource_subscriptions.rs  # Live MCP resource subscription monitor (`discord://phoenix/events`)
```

## Sunbird WASM Plugin Layout (`plugin/discord-mcp/src/`)

The plugin targets `wasm32-unknown-unknown` and compiles against the upstream `sunbird:plugin@0.1.0` component ABI (21 WIT interfaces):

```text
plugin/discord-mcp/src/
├── lib.rs                     # Plugin entry point, Sunbird hooks, and lifecycle setup
├── bridge.rs                  # Loopback HTTP client and bridge capability sync
├── config.rs                  # Settings persistence and language resolution
├── context.rs                 # Channel message fetching, SQLite cache lookups, avatars, and entity enrichment
├── dialogs.rs                 # Native Sunbird modal dialogs (language picker, custom executable, status)
├── digest.rs                  # Channel Digest orchestration, exact message counting, and status polling
├── hooks.rs                   # Sunbird UI hook identifiers
├── i18n.rs / i18n_extra.rs    # 36 localized UI string packs
├── languages.rs               # 178 living languages catalog and English prompt builders
├── rpc/                       # 63 client RPC hooks (plus `START_CALL` with the `dm-calls` feature) split into host_ui, appearance_audio, and discord_ops
├── settings_ui.rs             # Native Discord Settings page integration
├── state.rs                   # Plugin thread-local state and caches
├── tasks.rs                   # Inline message task submission (Translate, Summarize, Explain)
├── commands.rs                # 13 bilingual slash commands for the AI Assistant workspace
├── util/                      # Markdown, Discord mention/timestamp syntax, directives, media, and security filters
└── workspace/                 # AI Assistant sidebar/floating shell, chat view, summary tabs, autocomplete, and polling
```

## Request Flow

1. An MCP client sends a JSON-RPC request over stdio or authenticated `POST /mcp` on `127.0.0.1:7843`.
2. `mcp/validation.rs` validates required arguments and enforces `confirm: true` on destructive tools.
3. The host sends an authenticated loopback request to `discord-mcp bridge` (`127.0.0.1:7842`).
4. `bridge/security.rs` verifies the constant-time 256-bit Bearer token, `Origin` and `Host` headers, route allowlists, SSRF rules, and read-only SQL constraints.
5. The bridge queues an RPC item consumed over loopback long-poll by `discord-mcp.wasm`.
6. The WASM plugin executes the request inside the already-signed-in Discord Phoenix session via Sunbird's WIT interfaces and posts the result back to the bridge.
