#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../crates/discord-mcp-host"
cargo clippy --all-targets -- -D warnings
cargo test --verbose
cargo build --release --locked
