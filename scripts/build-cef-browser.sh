#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CEF_CRATE_DIR="$ROOT_DIR/crates/flowdock-cef"
OUT_DIR="${1:-$ROOT_DIR/dist}"
mkdir -p "$OUT_DIR"

echo "Building flowdock-cef release binaries..."
cargo build --release --manifest-path "$CEF_CRATE_DIR/Cargo.toml"

echo "Bundling FlowDockBrowser.app..."
rm -rf "$OUT_DIR/FlowDockBrowser.app" "$OUT_DIR/flowdock-browser.app"
(
  cd "$CEF_CRATE_DIR"
  cargo run --release --bin bundle-flowdock-browser -- "$OUT_DIR"
)

if [[ -d "$OUT_DIR/flowdock-browser.app" ]]; then
  mv "$OUT_DIR/flowdock-browser.app" "$OUT_DIR/FlowDockBrowser.app"
fi

if [[ -f "$OUT_DIR/FlowDockBrowser.app/Contents/Info.plist" ]]; then
  # Keep embedded CEF host out of macOS Dock (renders inside FlowDock's own window).
  /usr/libexec/PlistBuddy -c "Add :LSUIElement bool true" "$OUT_DIR/FlowDockBrowser.app/Contents/Info.plist" 2>/dev/null || \
    /usr/libexec/PlistBuddy -c "Set :LSUIElement true" "$OUT_DIR/FlowDockBrowser.app/Contents/Info.plist" 2>/dev/null || true
fi

if [[ ! -d "$OUT_DIR/FlowDockBrowser.app" ]]; then
  echo "Error: expected $OUT_DIR/FlowDockBrowser.app to be created" >&2
  exit 1
fi

echo "Created embedded CEF browser bundle: $OUT_DIR/FlowDockBrowser.app"
