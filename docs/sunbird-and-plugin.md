# Discord Phoenix and Sunbird Guide

`discord-mcp` connects directly to your running **Discord Phoenix** desktop session through [Sunbird](https://github.com/sunbird-tools/sunbird) without reading or extracting Discord user tokens.

## Official Sunbird vs Enhanced Fork

`discord-mcp.wasm` targets the standard upstream `sunbird:plugin@0.1.0` ABI (21 verified WIT interfaces) and probes the installed `libphoenix` loader at startup. No manual toggle is required.

| Capability | Official Sunbird (`sunbird-tools/sunbird`) | Enhanced Fork (`Estereg/sunbird`, [PR #1181](https://github.com/sunbird-tools/sunbird/pull/1181)) |
| :--- | :--- | :--- |
| All 303 Phoenix MCP tools, 63 RPC hooks, 60 Gateway events, SQLite cache | Full support | Full support |
| Inline hover actions (`Translate`, `Summarize`, `Ask AI`) and Channel Digest | Full support | Full support |
| AI Assistant panel layout | Floating window (`560x640`, bounded scroll) | Full-height right-docked resizable sidebar (`app-body` displacement) plus Float toggle |
| Composer submission | **Send** button and `Ctrl+Enter` | **Send** button, bare `Enter` submit (`Shift+Enter` for newline), and monotonic `set-input` sync |
| Links and inline media | Clickable link and image pill buttons | Inline clickable Markdown links, native `discord://` handoff, and clickable media viewer images |
| Attachment actions | Choice dialog | Action menu above the composer with keyboard navigation and outside-click dismissal |
| Desktop overlay behavior | Standard upstream Sunbird overlays | GPUI mouse occlusion (`BlockMouse`) and live Discord theme synchronization |

## Setup

### 1. Start the Local Bridge

```bash
discord-mcp bridge
```

The bridge generates a 256-bit Bearer token automatically:

- Linux / macOS: `~/.config/sunbird-orca/bridge.token` (`0600`)
- Windows: `%APPDATA%\sunbird-orca\bridge.token` (owner-only ACL)

### 2. Build and Install `discord-mcp.wasm`

Point the build script at a local checkout of either `sunbird-tools/sunbird` or `Estereg/sunbird`:

```bash
# Linux / macOS
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh --install
```

```powershell
# Windows (PowerShell)
.\scripts\build-plugin.ps1 -SunbirdRepo C:\path\to\sunbird -Install
```

The script compiles the WASM component in release mode and, on Linux/macOS when a local `libphoenix` library is found, verifies all 21 WIT interfaces against the Sunbird runtime before installing.

### 3. Connect Inside Discord Phoenix

1. Open **Settings > Sunbird** and enable **discord-mcp**.
2. Paste your `bridge.token` into **Bridge Token**.
3. Click **Bridge Status** to verify `Connected: Yes`.

## Optional: Installing the Enhanced Fork Loader

Until [PR #1181](https://github.com/sunbird-tools/sunbird/pull/1181) merges upstream, you can build `phoenix-loader` from [`Estereg/sunbird`](https://github.com/Estereg/sunbird) to unlock docked sidebars, bare `Enter` submit, mouse occlusion, and live composer theme sync:

```bash
git clone https://github.com/Estereg/sunbird.git
cd sunbird
```

**Linux (x86-64 / arm64):**

```bash
cargo build --release -p phoenix-loader
install -m 755 target/release/libphoenix.so "$HOME/.local/share/sunbird/libphoenix.so"
```

**Windows (x86-64 / arm64):**

```powershell
cargo build --release -p phoenix-loader -p phoenix-inject
Copy-Item -Force target\release\phoenix.dll "$env:LOCALAPPDATA\Sunbird\phoenix.dll"
```

**macOS (Apple Silicon / Intel):**

```bash
cargo build --release -p phoenix-loader
cp -f target/release/libphoenix.dylib "$HOME/Library/Application Support/Sunbird/libphoenix.dylib"
```

Disable **Auto-Update** under **Settings > Sunbird > Updater** (or set `auto_update=false` in `launcher.conf`) so the launcher keeps your fork build. Once PR #1181 merges, official Sunbird releases will enable these capabilities automatically.

## DM Calls

An MCP client can ring one allowed person in a one-to-one DM, follow the call, play audio into it, and hang up. Calls are off until you set both an account and a recipient.

### 1. Build the Plugin With Call Support

Calls need a Sunbird with the `start-call` function in `wit/discord.wit`. The build scripts look for it and print `DM calls: on` or `DM calls: off`. Sunbird refuses to load a plugin that imports a function it does not have, so build the plugin against the same Sunbird that runs it. Without call support, `phoenix_start_dm_call` fails with an error and rings nobody.

### 2. Start the Bridge With a Call Policy

| Variable | Default | Meaning |
| :--- | :--- | :--- |
| `DISCORD_MCP_CALL_ACCOUNT` | none | User ID of the only account that may call. It must be the account in front. |
| `DISCORD_MCP_CALL_RECIPIENTS` | none | Comma-separated user IDs that may be called. |
| `DISCORD_MCP_CALL_COOLDOWN_SECONDS` | `60` | Pause between calls (0 to 3600). |
| `DISCORD_MCP_CALL_MAX_SECONDS` | `600` | Longest connected call before the bridge hangs up (1 to 3600). |
| `DISCORD_MCP_CALL_AUDIO_DIR` | `call-audio` in the config folder | The only folder `media_play_to_call` reads files from. |
| `DISCORD_MCP_CALL_SINK` | `discord_mcp_mic` | Sink whose monitor Discord uses as its microphone. |
| `DISCORD_MCP_CALL_SPEECH_COMMAND` | none | Program that reads text on stdin and writes a WAV to the path in its first argument. `text` needs it, here and in `phoenix_start_dm_call`. |

A value the bridge cannot read turns calls off and prints the reason.

### 3. Call

1. `phoenix_start_dm_call` with `recipient_id`, `confirm: true`, and optionally `ring_timeout_seconds` (5 to 60, default 30). The answer holds the `channel_id`.
2. `phoenix_dm_call_status` until `state` is `connected`. A call ends as `ended`, `declined`, `no_answer`, or `failed`, with a `reason`. `duration_seconds` counts from the moment the person joined.
3. `media_play_to_call` with a `file` or `text`. `file` is a name inside the call audio folder or a full path to it. In Discord, pick the virtual microphone as the input device first.
4. `phoenix_end_dm_call`.

To only leave a message, give `phoenix_start_dm_call` a `text` or `file`, and `hang_up_after: true`. The bridge prepares the audio before it rings, so nobody is called when that fails, and plays it as soon as the person is there. Without `hang_up_after` the call stays open.

The bridge hangs up by itself when nobody answers in time, the recipient leaves, the maximum duration passes, Discord or its plugin stops answering for 20 seconds, or the bridge stops normally. Hanging up answers within 5 seconds: `reason` says so when Discord has not confirmed by then that the account left, and no other call starts until it did. Read [the limits](security.md#dm-calls) before you use it.

### 4. Simple Local TTS Example (Piper)

To use `text` with a lightweight local TTS like [Piper](https://github.com/OHF-Voice/piper1-gpl), point `DISCORD_MCP_CALL_SPEECH_COMMAND` to a small wrapper script:

```bash
#!/bin/sh
piper --model /path/to/voice.onnx --output_file "$1"
```

Create the virtual microphone (`media_virtual_mic` with `create`), select it as Discord's input device, and turn off Discord noise suppression so synthetic voices are not clipped.

## Plugin Features

- **AI Assistant Panel (`Ctrl+Shift+A` or composer button):** Per-channel and global persistent chat history, 13 bilingual slash commands (`/summarize`, `/translate`, `/explain`, `/reply`, `/search`, `/send`, `/attach`, `/thread`, `/context`, `/chat`, `/global`, `/clear`, `/help`), live `@user`, `@&role`, and `#channel` autocomplete, local file attachments, read-only `discord-query` blocks, and user-confirmed `discord-action` execution.
- **Channel Digest:** Right-click any channel or DM (including read-only channels) to summarize 25, 50, or 100 recent usable messages. Browse results with **Summary**, **Topics**, and **Attachments** tabs, copy the active section, or ask a follow-up question without overwriting your draft.
- **Inline Message Actions:** One-click `Translate`, `Summarize`, and `Ask AI` hover buttons plus a message context menu rendering non-destructive Markdown blockquotes inline below the message.
- **Native Settings & Localization:** 36 UI language packs and separate **Plugin Language** (default English `en`) and **Translation Language** (default Spanish `es`) pickers spanning 178 living languages, plus provider selection, model overrides, excluded channel IDs, and masked secret storage.

## Troubleshooting

- **Bridge shows disconnected:** Run `discord-mcp doctor` to verify the bridge is listening on `127.0.0.1:7842` and that the token in Settings matches `bridge.token`.
- **Non-loopback bridge URL rejected:** The plugin rejects any non-loopback `bridge_url` (including spoofed authorities) and reverts invalid values automatically.
- **Windows / macOS live testing:** Linux is verified live end to end. Windows and macOS host builds and tests run in GitHub Actions CI (`windows-latest`, `macos-latest`), while live desktop Sunbird plugin testing on Windows (`%LOCALAPPDATA%\DiscordPhoenix\sunbird\plugins`) and macOS (`~/Library/Application Support/libdiscord/sunbird/plugins`) has not yet been performed on real hardware. Community reports are welcome via GitHub Issues.
