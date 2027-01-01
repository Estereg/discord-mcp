# Contributing to `discord-mcp`

Thank you for your interest in contributing. `discord-mcp` started as a personal experimental Rust project and was open-sourced so others can use it, test it across different setups, report bugs, and help improve it.

## Where Help Is Most Valuable

- **Windows 10 / 11 and macOS live testing:** The Rust host builds and passes automated tests in Linux, Windows, and macOS CI, but live desktop testing with Discord Phoenix, Sunbird, local AI CLIs, and media tools has primarily been done on Linux. Real-world reports and fixes for Windows and macOS are especially welcome.
- **AI provider CLI updates:** CLI flags for tools like Claude Code, Codex, Antigravity, Gemini CLI, OpenCode, Kiro, Cursor, Ollama, Orca, and T3 Code evolve quickly. PRs that update verified flags and tests in `crates/discord-mcp-host/src/ai_runner/` are always appreciated.
- **Bug reports and edge cases:** Clear reproduction steps, `discord-mcp doctor` output (with any private paths redacted), and OS/Sunbird version details make issues much easier to fix.

## Local Development

### Prerequisites

- Rust stable toolchain (`rustup`, `clippy`, `rustfmt`)
- Python 3 (for the stdio and Streamable HTTP MCP contract suite)
- Optional: a local checkout of [`sunbird-tools/sunbird`](https://github.com/sunbird-tools/sunbird) or [`Estereg/sunbird`](https://github.com/Estereg/sunbird) if you are modifying `plugin/discord-mcp`

### Validation Commands

Before opening a pull request, run the full validation suite:

```bash
# Format, clippy (-D warnings), unit + CLI integration tests, release build, and 303-tool contract checks
./scripts/test-all.sh
```

If you modified dependencies or `Cargo.lock`:

```bash
cd crates/discord-mcp-host
cargo deny --config deny.toml check advisories licenses bans sources
cargo audit
```

If you modified the Sunbird WASM plugin:

```bash
SUNBIRD_REPO=/path/to/sunbird ./scripts/build-plugin.sh
```

## Pull Request Guidelines

- Keep changes focused and grouped into clean, logical commits with imperative English messages (for example, `fix(bridge): discover Wayland display for Linux file picker`).
- Keep all source code, comments, tests, logs, and documentation in clear English (except intentional UI localizations in `i18n.rs`, `i18n_extra.rs`, and `languages.rs`).
- Do not add `#[allow(...)]` suppressions to silence clippy warnings or remove tests to make CI pass.
- Never commit tokens, `.env` files, personal paths, or private Discord conversations.
- Add or update unit tests for behavioral changes and security fixes.
