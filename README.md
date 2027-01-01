<div align="center">

# `discord-mcp`

**A pure-Rust MCP server, authenticated local bridge, CLI, and native Sunbird WebAssembly plugin built exclusively for Discord Phoenix.**

[![CI](https://github.com/Estereg/discord-mcp/actions/workflows/ci.yml/badge.svg)](https://github.com/Estereg/discord-mcp/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Pure%20Rust-F0883E.svg)](crates/discord-mcp-host/Cargo.toml)
[![Platform](https://img.shields.io/badge/Platform-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey.svg)](#platform-support)

[What It Does](#what-you-can-do) · [Architecture](#architecture) · [Quick Start](#quick-start) · [MCP Clients](#connecting-mcp-clients) · [Documentation](#documentation) · [Security](#security) · [Contributing](#contributing)

</div>

---

`discord-mcp` connects AI coding agents and in-client AI workflows directly to your signed-in **Discord Phoenix** desktop session via **Sunbird** (`sunbird:plugin@0.1.0`) from a single pure-Rust binary, with **no Node.js runtime**, **no Discord bot setup**, and **zero Discord user token extraction**.

It works automatically on both official [`sunbird-tools/sunbird`](https://github.com/sunbird-tools/sunbird) and [`Estereg/sunbird`](https://github.com/Estereg/sunbird) (pending [PR #1181](https://github.com/sunbird-tools/sunbird/pull/1181)).

> Looking for a standard Bot API MCP server instead? Community projects like [`SaseQ/discord-mcp`](https://github.com/SaseQ/discord-mcp), [`wjrosa/discord-mcp`](https://github.com/wjrosa/discord-mcp), and [`ExilProductions/discord-mcp`](https://github.com/ExilProductions/discord-mcp) already cover Discord Bot tokens well. `discord-mcp` focuses exclusively on native **Discord Phoenix + Sunbird** integration.

---

## What You Can Do

<table>
  <thead>
    <tr>
      <th width="50%" align="left">For AI Coding Agents (MCP Server &amp; CLI)</th>
      <th width="50%" align="left">Inside Discord Phoenix (Sunbird WASM Plugin)</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td valign="top">
        • Expose <strong>303 Discord Phoenix &amp; Sunbird tools</strong> over <strong>stdio</strong> (JSON-RPC 2.0) or authenticated <strong>Streamable HTTP + SSE</strong>.<br><br>
        • Filter the catalog with <code>--toolset core</code> (18 daily tools) and <code>--compact-schemas</code> to keep LLM context lean.<br><br>
        • Access messages, threads, guilds, moderation, AutoMod, webhooks, polls, user relationships, notes, saved messages, SQLite cache, 60 live Gateway events, and 63 native Sunbird UI/audio/screen-share hooks.<br><br>
        • Protect write operations with MCP annotations and mandatory <code>confirm: true</code> guards on destructive tools.
      </td>
      <td valign="top">
        • Open an adaptive <strong>AI Assistant</strong> panel (<code>Ctrl+Shift+A</code>) with per-channel and global history, 13 slash commands, native file attachments, real user avatars in recent message pickers, and live <code>@user</code>, <code>@&amp;role</code>, and <code>#channel</code> autocomplete.<br><br>
        • Generate <strong>Channel Digests</strong> (25, 50, or 100 recent messages) with <strong>Summary</strong>, <strong>Topics</strong>, and <strong>Attachments</strong> tabs.<br><br>
        • Trigger one-click <strong>Translate</strong>, <strong>Summarize</strong>, and <strong>Ask AI</strong> inline hover actions on messages.<br><br>
        • Choose from 21 built-in AI CLI/desktop providers plus custom executables, localized across 36 UI packs and 178 languages.
      </td>
    </tr>
  </tbody>
</table>

---

## Architecture

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/architecture-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/architecture-light.svg">
    <img alt="discord-mcp Discord Phoenix and Sunbird architecture" src="docs/assets/architecture-dark.svg" width="100%">
  </picture>
</p>

All host modes live in the single `discord-mcp` binary:

| Command | Transport / Bind | Purpose |
| :--- | :--- | :--- |
| `discord-mcp bridge` | `127.0.0.1:7842` | Authenticated loopback bridge for `discord-mcp.wasm`, local AI runner, chat/digest storage, and local media endpoints. |
| `discord-mcp mcp [options]` | `stdin` / `stdout` | Primary JSON-RPC 2.0 MCP server (`2025-11-25` through `2024-11-05`). |
| `discord-mcp mcp-http [options]` | `127.0.0.1:7843` | Authenticated Streamable HTTP + SSE MCP server with live `discord://phoenix/events` subscriptions. |
| `discord-mcp cli <cmd>` | Loopback HTTP | Direct shell commands against the local bridge. |
| `discord-mcp doctor` | Local diagnostics | Checks config paths, bridge health, detected Sunbird runtime capabilities, and local media tools. |

See [docs/architecture.md](docs/architecture.md) for the full Rust module layout and request trust boundaries.

---

## Quick Start

### 1. Install `discord-mcp`

**Linux x86_64 / macOS arm64 (prebuilt release):**

```bash
curl -fsSL https://raw.githubusercontent.com/Estereg/discord-mcp/main/scripts/install.sh | bash
# Optional (Linux): install and enable the user bridge systemd service
curl -fsSL https://raw.githubusercontent.com/Estereg/discord-mcp/main/scripts/install.sh | bash -s -- --systemd
```

**Windows 10 / 11 (PowerShell):**

```powershell
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp
.\scripts\install.ps1
```

**Build from source (Linux, Windows, macOS):**

```bash
git clone https://github.com/Estereg/discord-mcp.git
cd discord-mcp/crates/discord-mcp-host
cargo build --release --locked
```

### 2. Start the Bridge & Install `discord-mcp.wasm`

1. Start the local loopback bridge:
   ```bash
   discord-mcp bridge
   ```
2. Build and install `discord-mcp.wasm` against either official `sunbird-tools/sunbird` or `Estereg/sunbird`:
   ```bash
   # Linux / macOS
   SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
   ```
   ```powershell
   # Windows (PowerShell)
   .\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
   ```
3. In Discord Phoenix, open **Settings > Sunbird**, enable **discord-mcp**, paste the generated token from `~/.config/sunbird-orca/bridge.token` (or `%APPDATA%\sunbird-orca\bridge.token`), and click **Bridge Status**.
4. Verify your setup at any time with `discord-mcp doctor`.

See [docs/sunbird-and-plugin.md](docs/sunbird-and-plugin.md) for Official Sunbird vs `Estereg/sunbird` fork details.

---

## Connecting MCP Clients

**Claude Code:**

```bash
claude mcp add discord-mcp -- ~/.local/bin/discord-mcp mcp --toolset core
```

**OpenAI Codex (`~/.codex/config.toml`):**

```toml
[mcp_servers.discord-mcp]
command = "discord-mcp"
args = ["mcp", "--toolset", "core"]
```

**T3 Code, Orca, Cursor, OpenCode, Gemini CLI, Antigravity, Kiro, Windsurf, Claude Desktop, and VS Code:**

```json
{
  "mcpServers": {
    "discord-mcp": {
      "command": "discord-mcp",
      "args": ["mcp", "--toolset", "core"]
    }
  }
}
```

### Context Size Controls

| Flag / Environment Variable | Values | Effect |
| :--- | :--- | :--- |
| `--toolset` / `MCP_TOOLSETS` | `all`, `core`, `messages`, `guilds`, `moderation`, `threads`, `voice`, `social`, `ai`, `media`, `phoenix_ui`, `webhooks`, `expressions` | Comma-separated categories (`core` exposes 18 essential daily tools). |
| `--compact-schemas` / `MCP_COMPACT_SCHEMAS=1` | boolean | Strips nested property descriptions while preserving types and required fields. |
| `MCP_TOOLS_PAGE_SIZE` | positive integer | Enables cursor-based pagination on `tools/list`. |

---

## Documentation

| Document | Contents |
| :--- | :--- |
| [Architecture](docs/architecture.md) | Host and WASM plugin module layout, subcommands, and request trust boundaries. |
| [Discord Phoenix & Sunbird Guide](docs/sunbird-and-plugin.md) | Plugin setup, Official Sunbird vs `Estereg/sunbird` fork comparison, UI features, and troubleshooting. |
| [AI Provider Compatibility](docs/provider-compatibility.md) | Exact CLI flags, desktop launchers, execution modes, and custom executable templates. |
| [Security Model](docs/security.md) | Credential isolation, loopback auth, route/SSRF/SQL allowlists, subprocess isolation, and policy notice. |
| [Coverage Matrix](docs/coverage-matrix.md) | Complete 303-tool Phoenix + Sunbird catalog inventory, MCP protocol compliance, and verification scope. |
| [Agent Skill](skills/discord-mcp/SKILL.md) | Compact command and MCP reference tailored for AI coding agents. |

---

## Platform Support

| Component | Linux | Windows 10 / 11 | macOS |
| :--- | :--- | :--- | :--- |
| `discord-mcp` Rust host | Built, tested, and verified live | Built, linted, and tested in GitHub Actions CI | Built, linted, and tested in GitHub Actions CI (`macos-latest`) |
| `discord-mcp.wasm` (Official Sunbird) | Built, ABI-verified, and tested live | Supported via PowerShell build script (live testing welcome) | Supported via shell build script (live testing welcome) |
| `discord-mcp.wasm` (`Estereg/sunbird` fork) | Verified live with docked sidebar mode | Source build (`phoenix-loader` + `phoenix-inject`) | Source build (`phoenix-loader`) |
| Local media (`media_*`) | `spectacle`, `grim`, `gnome-screenshot`, or `scrot`, `ffmpeg` + PipeWire/PulseAudio, `pactl` | PowerShell screenshot, `ffmpeg` DirectShow (`virtual_mic` returns 501) | `screencapture`, `system_profiler`, `ffmpeg` AVFoundation (`virtual_mic` returns 501, untested live) |

---

## Security

- **Zero token extraction:** Never reads Discord desktop storage, browser cookies, or exports user tokens.
- **Loopback-only IPC:** `bridge` and `mcp-http` bind strictly to `127.0.0.1`, enforce constant-time Bearer authentication (`subtle`), and validate `Origin` and `Host` headers.
- **Defense in depth:** Strict route, SSRF (including IPv4-mapped IPv6 and embedded credentials), and read-only SQL allowlists, secret-stripped child processes, and `confirm: true` on destructive tools.
- **DM calls off by default:** Only the account and recipients you list can be used. See [DM Calls](docs/sunbird-and-plugin.md#dm-calls).

`discord-mcp` is an unofficial client bridge for Discord Phoenix. Automating regular user accounts may violate [Discord's policy on automated user accounts](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots). Use only where permitted. See [docs/security.md](docs/security.md) for the full threat model.

---

## Contributing

Contributions, bug reports, and platform test reports are welcome, especially on **Windows 10 / 11** and **macOS**.

```bash
# Run formatting, clippy (-D warnings), unit + CLI tests, release build, and 303-tool contract checks
./scripts/test-all.sh
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for development setup, validation commands, and pull request guidelines.

---

## License

- `crates/discord-mcp-host` and `plugin/discord-mcp`: **MIT License** ([LICENSE](LICENSE)).
- Sunbird SDK and runtime: **EUPL-1.2** in [`sunbird-tools/sunbird`](https://github.com/sunbird-tools/sunbird) and [`Estereg/sunbird`](https://github.com/Estereg/sunbird).
