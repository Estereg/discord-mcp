#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ -n "${SUNBIRD_REPO:-}" ]; then
  SUNBIRD_REPO="$SUNBIRD_REPO"
elif [ -d "$ROOT/sunbird-repo" ]; then
  SUNBIRD_REPO="$ROOT/sunbird-repo"
elif [ -d "$ROOT/../sunbird" ]; then
  SUNBIRD_REPO="$ROOT/../sunbird"
elif [ -d "$ROOT/../sunbird-orca/sunbird-repo" ]; then
  SUNBIRD_REPO="$ROOT/../sunbird-orca/sunbird-repo"
else
  echo "SUNBIRD_REPO is not set and no sibling Sunbird checkout was found." >&2
  echo "Clone https://github.com/sunbird-tools/sunbird.git (official) or https://github.com/Estereg/sunbird.git (enhanced fork) and set SUNBIRD_REPO=/path/to/sunbird." >&2
  exit 1
fi
PLUGIN_DIR="$ROOT/plugin/discord-mcp"
SHIM_DIR=""
mkdir -p "$ROOT/dist"

if [ ! -d "$SUNBIRD_REPO" ]; then
  echo "SUNBIRD_REPO not found at $SUNBIRD_REPO" >&2
  exit 1
fi

if ! command -v wasm-opt >/dev/null 2>&1; then
  SHIM_DIR="$(mktemp -d)"
  cat > "$SHIM_DIR/wasm-opt" <<'EOF'
#!/bin/sh
out=""; in=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -o=*) out="${1#-o=}"; shift ;;
    -*) shift ;;
    *) in="$1"; shift ;;
  esac
done
[ -n "$in" ] && [ -n "$out" ] && cp "$in" "$out"
EOF
  chmod +x "$SHIM_DIR/wasm-opt"
  export PATH="$SHIM_DIR:$PATH"
fi

PLUGIN_WORKSPACE_DIR="$SUNBIRD_REPO/plugins/discord-mcp"
PLUGINS_CARGO_TOML="$SUNBIRD_REPO/plugins/Cargo.toml"
PLUGINS_CARGO_LOCK="$SUNBIRD_REPO/plugins/Cargo.lock"
RESTORE_DIR=""
CREATED_PLUGIN_DIR=0

cleanup() {
  if [ -n "$SHIM_DIR" ] && [ -d "$SHIM_DIR" ]; then
    rm -rf "$SHIM_DIR"
  fi
  if [ -n "$RESTORE_DIR" ] && [ -d "$RESTORE_DIR" ]; then
    [ -f "$RESTORE_DIR/Cargo.toml" ] && cp -f "$RESTORE_DIR/Cargo.toml" "$PLUGINS_CARGO_TOML"
    [ -f "$RESTORE_DIR/Cargo.lock" ] && cp -f "$RESTORE_DIR/Cargo.lock" "$PLUGINS_CARGO_LOCK"
    rm -rf "$RESTORE_DIR"
  fi
  if [ "$CREATED_PLUGIN_DIR" -eq 1 ]; then
    rm -rf "$PLUGIN_WORKSPACE_DIR"
  fi
}
trap cleanup EXIT

if [ ! -d "$PLUGIN_WORKSPACE_DIR" ]; then
  CREATED_PLUGIN_DIR=1
fi
rm -rf "$PLUGIN_WORKSPACE_DIR/src"
mkdir -p "$PLUGIN_WORKSPACE_DIR/src"
cp -f "$PLUGIN_DIR/Cargo.toml" "$PLUGIN_WORKSPACE_DIR/Cargo.toml"
cp -a "$PLUGIN_DIR/src/." "$PLUGIN_WORKSPACE_DIR/src/"
# A plugin only loads on a Sunbird that has every function it imports.
if grep -q 'start-call:' "$SUNBIRD_REPO/wit/discord.wit"; then
  sed 's/^default = \[\]$/default = ["dm-calls"]/' "$PLUGIN_DIR/Cargo.toml" > "$PLUGIN_WORKSPACE_DIR/Cargo.toml"
  echo "DM calls: on, this Sunbird has start-call"
else
  echo "DM calls: off, this Sunbird has no start-call"
fi

if [ -f "$PLUGINS_CARGO_TOML" ] && ! grep -q '"discord-mcp"' "$PLUGINS_CARGO_TOML"; then
  RESTORE_DIR="$(mktemp -d)"
  cp -f "$PLUGINS_CARGO_TOML" "$RESTORE_DIR/Cargo.toml"
  [ -f "$PLUGINS_CARGO_LOCK" ] && cp -f "$PLUGINS_CARGO_LOCK" "$RESTORE_DIR/Cargo.lock"
  python3 - "$PLUGINS_CARGO_TOML" <<'PY'
import pathlib, re, sys
p = pathlib.Path(sys.argv[1])
text = p.read_text(encoding="utf-8")
updated, n = re.subn(r'(members\s*=\s*\[\s*\n)', r'\1  "discord-mcp",\n', text, count=1)
if n != 1:
    print("Failed to register discord-mcp in plugins/Cargo.toml", file=sys.stderr)
    sys.exit(1)
p.write_text(updated, encoding="utf-8")
PY
fi

(cd "$SUNBIRD_REPO" && cargo run --release -p plugin-pack -- plugins/discord-mcp --out "$ROOT/dist")

HOST_LIB="${SUNBIRD_HOST_LIB:-}"
if [ -z "$HOST_LIB" ]; then
  for candidate in \
    "$SUNBIRD_REPO/target/release/libphoenix.so" \
    "$SUNBIRD_REPO/target/release/libphoenix.dylib" \
    "$SUNBIRD_REPO/target/dev-fast/libphoenix.so" \
    "$SUNBIRD_REPO/target/dev-fast/libphoenix.dylib" \
    "$HOME/.local/share/sunbird/libphoenix.so" \
    "$HOME/Library/Application Support/Sunbird/libphoenix.dylib"
  do
    if [ -f "$candidate" ]; then
      HOST_LIB="$candidate"
      break
    fi
  done
fi

if [ -n "$HOST_LIB" ] && [ -f "$HOST_LIB" ]; then
  python3 - "$ROOT/dist/discord-mcp.wasm" "$HOST_LIB" <<'PY'
import pathlib, re, sys
wasm = pathlib.Path(sys.argv[1]).read_bytes()
host = pathlib.Path(sys.argv[2]).read_bytes()
ifaces = sorted(set(re.findall(rb"sunbird:plugin/[a-z0-9-]+@[0-9.]+", wasm)))
missing = [i.decode() for i in ifaces if i not in host]
if missing:
    print("ABI ERROR: missing interfaces:", missing, file=sys.stderr)
    sys.exit(1)
print(f"ABI OK: {len(ifaces)} interfaces verified against {pathlib.Path(sys.argv[2]).name}")
PY
fi

if [ "${1:-}" = "--install" ]; then
  if [ -n "${PHOENIX_HOME:-}" ]; then
    PLUGIN_DEST_DIR="$PHOENIX_HOME/plugins"
  elif [ "$(uname -s)" = "Darwin" ]; then
    BASE_DATA="${LIBDISCORD_DATA_DIR:-$HOME/Library/Application Support/libdiscord}"
    PLUGIN_DEST_DIR="$BASE_DATA/sunbird/plugins"
  else
    BASE_DATA="${LIBDISCORD_DATA_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/discord-phoenix}"
    PLUGIN_DEST_DIR="$BASE_DATA/sunbird/plugins"
  fi
  DEST="$PLUGIN_DEST_DIR/discord-mcp.wasm"
  mkdir -p "$PLUGIN_DEST_DIR"
  install -m 600 "$ROOT/dist/discord-mcp.wasm" "$DEST"
  echo "Installed to $DEST"
fi
