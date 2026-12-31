#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEFAULT_VERSION="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["version"])' "$ROOT_DIR/nsh.json" 2>/dev/null || echo "0.1.0")"
VERSION="${FLOWDOCK_VERSION:-$DEFAULT_VERSION}"
ARCH="${FLOWDOCK_ARCH:-$(uname -m)}"
OUT_APP="${1:-$ROOT_DIR/dist/FlowDock.app}"
OUT_DIR="$(cd "$(dirname "$OUT_APP")" 2>/dev/null && pwd || dirname "$OUT_APP")"
mkdir -p "$OUT_DIR"

if [[ -n "${FLOWDOCK_SIGN_IDENTITY:-}" ]]; then
  SIGN_IDENTITY="$FLOWDOCK_SIGN_IDENTITY"
else
  DEV_ID_IDENTITY="$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/"Developer ID Application:/{print $2; exit}' || true)"
  if [[ -n "$DEV_ID_IDENTITY" ]]; then
    SIGN_IDENTITY="$DEV_ID_IDENTITY"
  else
    SIGN_IDENTITY="-"
  fi
fi

if [[ "${FLOWDOCK_SKIP_BUILD:-0}" != "1" ]]; then
  NSH_BIN="${NSH_BIN:-$(command -v nsh || true)}"
  if [[ -z "$NSH_BIN" && -x "$HOME/.local/bin/nsh" ]]; then
    NSH_BIN="$HOME/.local/bin/nsh"
  fi
  if [[ -z "$NSH_BIN" ]]; then
    echo "Error: nsh CLI not found on PATH or at \$HOME/.local/bin/nsh" >&2
    exit 1
  fi

  STAGE_OUT="$OUT_DIR"
  BUILT_APP="$STAGE_OUT/FlowDock.app"
  PKG_ARGS=(--target macos --arch "$ARCH" --app-version "$VERSION" --out "$STAGE_OUT")
  if [[ -f "$ROOT_DIR/assets/icon.png" ]]; then
    PKG_ARGS+=(--icon "$ROOT_DIR/assets/icon.png")
  fi
  echo "Packaging FlowDock.app (version=$VERSION, arch=$ARCH)..."
  (
    cd "$ROOT_DIR"
    "$NSH_BIN" package "${PKG_ARGS[@]}"
  )

  if [[ "$BUILT_APP" != "$OUT_APP" ]]; then
    rm -rf "$OUT_APP"
    mv "$BUILT_APP" "$OUT_APP"
  fi
fi

if [[ ! -d "$OUT_APP" ]]; then
  echo "Error: $OUT_APP not found." >&2
  exit 1
fi

# Bundle embedded CEF browser sidecar if built (dist/FlowDockBrowser.app)
CEF_BUNDLE="${FLOWDOCK_CEF_BUNDLE:-$ROOT_DIR/dist/FlowDockBrowser.app}"
if [[ -d "$CEF_BUNDLE" ]]; then
  echo "Embedding $CEF_BUNDLE into $OUT_APP/Contents/Helpers/FlowDockBrowser.app..."
  mkdir -p "$OUT_APP/Contents/Helpers"
  rm -rf "$OUT_APP/Contents/Helpers/FlowDockBrowser.app"
  ditto "$CEF_BUNDLE" "$OUT_APP/Contents/Helpers/FlowDockBrowser.app"
fi

echo "Signing $OUT_APP with identity '$SIGN_IDENTITY'..."
if [[ "$SIGN_IDENTITY" == "-" ]]; then
  codesign --force --deep --sign "-" "$OUT_APP"
else
  CEF_ENTITLEMENTS="$ROOT_DIR/assets/cef-entitlements.plist"
  while IFS= read -r -d '' nested; do
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$nested"
  done < <(find "$OUT_APP/Contents" -type f \( -name "*.dylib" -o -name "*.so" \) -print0)
  while IFS= read -r -d '' fw; do
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$fw"
  done < <(find "$OUT_APP/Contents" -depth -type d -name "*.framework" -print0)
  while IFS= read -r -d '' helper_app; do
    if [[ -f "$CEF_ENTITLEMENTS" ]]; then
      codesign --force --options runtime --timestamp --entitlements "$CEF_ENTITLEMENTS" --sign "$SIGN_IDENTITY" "$helper_app"
    else
      codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$helper_app"
    fi
  done < <(find "$OUT_APP/Contents" -depth -type d -name "*.app" -print0)
  if [[ -f "$OUT_APP/Contents/MacOS/FlowDock" ]]; then
    codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$OUT_APP/Contents/MacOS/FlowDock"
  fi
  codesign --force --options runtime --timestamp --sign "$SIGN_IDENTITY" "$OUT_APP"
fi

codesign --verify --deep --strict --verbose=2 "$OUT_APP"
codesign -dr - "$OUT_APP"

echo "Built and verified $OUT_APP"
