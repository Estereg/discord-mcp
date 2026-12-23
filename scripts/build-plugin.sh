#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SUNBIRD_REPO="${SUNBIRD_REPO:-$ROOT/sunbird-repo}"
PLUGIN_DIR="$ROOT/plugin/orca-control"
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

cargo run --manifest-path "$SUNBIRD_REPO/Cargo.toml" -p plugin-pack -- \
  "$PLUGIN_DIR" --out "$ROOT/dist"

if [ -f "$HOME/.local/share/sunbird/libphoenix.so" ]; then
  python3 - "$ROOT/dist/orca-control.wasm" <<'PY'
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
  DEST="$HOME/.local/share/discord-phoenix/sunbird/plugins/orca-control.wasm"
  mkdir -p "$(dirname "$DEST")"
  install -m 600 "$ROOT/dist/orca-control.wasm" "$DEST"
  echo "Installed to $DEST"
fi
