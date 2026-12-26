# AI Provider Compatibility

This document lists the exact commands assembled by `discord-mcp` for the providers exposed in Settings. The host never sends a Discord token to any AI provider. Prompts are passed to the configured local CLI or custom executable.

## CLI Providers

| Provider | Mode | Command assembled | Official reference | Verification status |
| --- | --- | --- | --- | --- |
| OpenAI Codex | CLI | `codex exec --skip-git-repo-check --ephemeral --sandbox read-only -o <tmp> [-m MODEL]` (prompt via stdin) | [Codex CLI docs](https://developers.openai.com/codex/) | Argument construction and process lifecycle tested. Live account not tested in CI. |
| Claude Code | CLI | `claude --input-format text [--model MODEL] -p` (prompt via stdin) | [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference) | Argument construction tested. Live account not tested in CI. |
| Gemini CLI | CLI | `gemini [-m MODEL] -p ""` (prompt via stdin) | [Gemini CLI reference](https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/cli-reference.md) | Argument construction tested. Stdin avoids Windows command-line length limits. |
| Ollama | CLI | `ollama run <MODEL or llama3.2> <PROMPT>` | [Ollama CLI reference](https://docs.ollama.com/cli) | Argument construction tested. Requires a running local Ollama daemon for live use. |
| OpenCode | CLI | `opencode run [-m MODEL] <PROMPT>` | [OpenCode CLI docs](https://opencode.ai/docs/cli/) | Argument construction tested. Binary not tested live in CI. |
| Cursor Agent | CLI | `cursor-agent -p [--model MODEL] <PROMPT>` | [Cursor CLI docs](https://cursor.com/en-US/cli) | Argument construction tested. Binary and account not tested live in CI. |
| Antigravity | CLI | `agy --disable-slash-commands --output-format text [--model MODEL] --print <PROMPT>` | [Antigravity CLI reference](https://antigravity.google/docs/cli/reference/) | Official flags reviewed. Live account not tested in CI. |
| Orca | CLI | Explicitly rejected for text completion | [Orca CLI overview](https://orca.dev/docs/cli/overview) | Rejected with an error explaining that `orca` controls workspaces and terminals rather than text completion. |

All built-in CLI runs execute with the system temporary directory as working directory, enforce a 240-second timeout, kill the child process on timeout or drop, decode output as lossy UTF-8, and reject empty responses.

## Execution Modes

- `auto`: runs CLI providers in completion mode and Desktop providers as detached launchers.
- `cli`: runs a CLI provider or custom executable with argument expansion.
- `stdin`: supported only for `custom` executables (rejected before launch for built-in providers).
- `desktop`: supported only for desktop providers and `custom` executables (rejected before launch for built-in CLI providers).

When a specific provider is selected, errors are surfaced directly instead of silently falling back to another tool.

## Desktop Launchers

Antigravity Desktop, OpenAI Codex Desktop, Claude Desktop, OpenCode Desktop, Ollama Desktop, Orca Desktop, T3 Code, Cursor, Windsurf, and VS Code are launch-only integrations. They spawn the installed application detached and return its process ID.

Because these applications do not expose a stable cross-platform prompt-delivery API, `discord-mcp` does not claim that a prompt was delivered into the desktop UI.

## Custom Executable

Custom executables support `argv` mode (default) and `stdin` mode:

- Arguments use shell-like quoting and replace `{prompt}` and `{model}` placeholders.
- In `stdin` mode, the prompt is written to standard input while optional arguments are still expanded.
- Executables are resolved from an absolute path or the system `PATH`.
- On Windows, `.cmd`, `.bat`, and `.ps1` targets are launched through `cmd.exe` or `powershell.exe` automatically.

## Platform Matrix

| Component | Linux | Windows 10 / 11 |
| --- | --- | --- |
| Rust host (`bridge`, `mcp`, `cli`) | Built, tested, and verified live | Built, linted, formatted, and tested in GitHub Actions CI |
| Plugin WASM (`discord-mcp.wasm`) | Built, ABI-verified, and installed locally | PowerShell build script supported, requires local Sunbird checkout for live verification |
| Binary discovery | Env var overrides, `$HOME/.local/bin`, standard paths, `PATH` | Env var overrides, `%USERPROFILE%\AppData\Local\...`, `PATH`, `.exe` / `.cmd` candidates |
| Windows script execution | Not applicable | Wraps `.cmd` / `.bat` with `cmd.exe /D /S /C` and `.ps1` with `powershell.exe -File` |
| Secret files | Temporary file replacement with `0600` permissions | Temporary file replacement with owner-only `icacls` permissions |

## Scope and Limits

Provider versions, local authentication state, model entitlements, and desktop installations vary per machine. Automated tests validate argument parsing, execution-mode validation, process lifecycle, error handling, secret file writes, and path boundaries. Live authenticated provider calls and live Windows desktop sessions require a real Windows workstation and user credentials.
