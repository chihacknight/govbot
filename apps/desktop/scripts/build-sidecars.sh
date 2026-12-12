#!/bin/sh
# Build the two programs Govbot Desktop ships with and put them where Tauri's
# `bundle.externalBin` expects them: src-tauri/binaries/<name>-<target triple>.
#
#   govbot      the Rust CLI          (actions/govbot)
#   govbot-mcp  the MCP server, compiled by Bun into one file, so Claude Code and
#               Claude Desktop can run it without Node   (actions/mcp)
#
# Usage: sh scripts/build-sidecars.sh [target-triple]   (default: this machine's)
# On Windows, run it from Git Bash.
set -eu

HERE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
TRIPLE="${1:-$(rustc -vV | sed -n 's/^host: //p')}"
OUT="$HERE/src-tauri/binaries"
mkdir -p "$OUT"
# Windows programs end in .exe; Tauri expects binaries/<name>-<triple>.exe there.
case "$TRIPLE" in *windows*) EXE=.exe ;; *) EXE= ;; esac

case "$TRIPLE" in
  aarch64-apple-darwin) BUN_TARGET=bun-darwin-arm64 ;;
  x86_64-apple-darwin) BUN_TARGET=bun-darwin-x64 ;;
  x86_64-unknown-linux-gnu) BUN_TARGET=bun-linux-x64 ;;
  aarch64-unknown-linux-gnu) BUN_TARGET=bun-linux-arm64 ;;
  x86_64-pc-windows-msvc) BUN_TARGET=bun-windows-x64 ;;
  *) echo "unsupported target: $TRIPLE" >&2; exit 1 ;;
esac

echo "==> govbot CLI ($TRIPLE)"
cargo build --release --bin govbot --target "$TRIPLE" \
  --manifest-path "$ROOT/actions/govbot/Cargo.toml"
cp "${CARGO_TARGET_DIR:-$ROOT/actions/govbot/target}/$TRIPLE/release/govbot$EXE" "$OUT/govbot-$TRIPLE$EXE"

echo "==> govbot-mcp ($BUN_TARGET)"
(cd "$ROOT/actions/mcp" && npm ci --silent)
bun build --compile --minify --target="$BUN_TARGET" \
  "$ROOT/actions/mcp/src/index.ts" --outfile "$OUT/govbot-mcp-$TRIPLE$EXE"

# On Windows the installer ships the Visual C++ runtime DLLs the programs need next to them
# (tauri.windows.conf.json), so a Windows without them can run the app.
case "$TRIPLE" in
  *windows*)
    echo "==> Visual C++ runtime DLLs"
    sh "$ROOT/scripts/windows-vc-runtime.sh" "$HERE/src-tauri/vcrt" \
      "$OUT/govbot-$TRIPLE$EXE" "$OUT/govbot-mcp-$TRIPLE$EXE"
    ;;
esac

ls -lh "$OUT"
