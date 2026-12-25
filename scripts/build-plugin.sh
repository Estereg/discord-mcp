#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ -n "${SUNBIRD_REPO:-}" ]; then
  SUNBIRD_REPO="$SUNBIRD_REPO"
elif [ -d "$ROOT/sunbird-repo" ]; then
  SUNBIRD_REPO="$ROOT/sunbird-repo"
elif [ -d "$ROOT/../sunbird-orca/sunbird-repo" ]; then
  SUNBIRD_REPO="$ROOT/../sunbird-orca/sunbird-repo"
else
  echo "SUNBIRD_REPO is not set and no sibling Sunbird checkout was found." >&2
  exit 1
fi
PLUGIN_DIR="$ROOT/plugin/discord-mcp"
SHIM_DIR="$ROOT/scripts/wasm-opt-shim-bin"
mkdir -p "$SHIM_DIR" "$ROOT/dist"

if [ ! -d "$SUNBIRD_REPO" ]; then
  echo "SUNBIRD_REPO not found at $SUNBIRD_REPO" >&2
  exit 1
fi

if ! command -v wasm-opt >/dev/null 2>&1; then
  cat > "$SHIM_DIR/wasm-opt" <<'EOF'
#!/bin/sh
out=""; in=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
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
mkdir -p "$PLUGIN_WORKSPACE_DIR/src"
cp -f "$PLUGIN_DIR/Cargo.toml" "$PLUGIN_WORKSPACE_DIR/Cargo.toml"
cp -a "$PLUGIN_DIR/src/." "$PLUGIN_WORKSPACE_DIR/src/"

(cd "$SUNBIRD_REPO" && cargo run --release -p plugin-pack -- plugins/discord-mcp --out "$ROOT/dist")

if [ -f "$HOME/.local/share/sunbird/libphoenix.so" ]; then
  python3 - "$ROOT/dist/discord-mcp.wasm" <<'PY'
import pathlib, re, sys
wasm = pathlib.Path(sys.argv[1]).read_bytes()
host = pathlib.Path.home().joinpath(".local/share/sunbird/libphoenix.so").read_bytes()
ifaces = sorted(set(re.findall(rb"sunbird:plugin/[a-z0-9-]+@[0-9.]+", wasm)))
missing = [i.decode() for i in ifaces if i not in host]
if missing:
    print("ABI ERROR: missing interfaces:", missing, file=sys.stderr)
    sys.exit(1)
print(f"ABI OK: {len(ifaces)} interfaces verified against libphoenix.so")
PY
fi

if [ "${1:-}" = "--install" ]; then
  DEST="$HOME/.local/share/discord-phoenix/sunbird/plugins/discord-mcp.wasm"
  mkdir -p "$(dirname "$DEST")"
  install -m 600 "$ROOT/dist/discord-mcp.wasm" "$DEST"
  echo "Installed to $DEST"
fi
