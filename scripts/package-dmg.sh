#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DEFAULT_VERSION="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["version"])' "$ROOT_DIR/nsh.json" 2>/dev/null || echo "1.0.0")"
VERSION="${FLOWDOCK_VERSION:-$DEFAULT_VERSION}"
ARCH="${FLOWDOCK_ARCH:-$(uname -m)}"
APP_PATH="$ROOT_DIR/dist/FlowDock.app"
DMG_PATH="$ROOT_DIR/dist/FlowDock-${VERSION}-${ARCH}.dmg"

mkdir -p "$ROOT_DIR/dist"
"$ROOT_DIR/scripts/build-app.sh" "$APP_PATH"

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

if [[ "${FLOWDOCK_NOTARIZE:-0}" == "1" ]]; then
  if [[ -z "${APPLE_NOTARY_KEY_PATH:-}" || -z "${APPLE_NOTARY_KEY_ID:-}" || -z "${APPLE_NOTARY_ISSUER_ID:-}" || ! -f "$APPLE_NOTARY_KEY_PATH" ]]; then
    echo "Error: FLOWDOCK_NOTARIZE=1 requires valid APPLE_NOTARY_KEY_PATH, APPLE_NOTARY_KEY_ID, and APPLE_NOTARY_ISSUER_ID." >&2
    exit 1
  fi
  APP_ZIP="$STAGE_DIR/FlowDock.zip"
  echo "Submitting FlowDock.app for Apple notarization..."
  ditto -c -k --keepParent "$APP_PATH" "$APP_ZIP"
  xcrun notarytool submit "$APP_ZIP" \
    --key "$APPLE_NOTARY_KEY_PATH" \
    --key-id "$APPLE_NOTARY_KEY_ID" \
    --issuer "$APPLE_NOTARY_ISSUER_ID" \
    --wait
  rm -f "$APP_ZIP"
  xcrun stapler staple "$APP_PATH"
  xcrun stapler validate "$APP_PATH"
  spctl --assess --type execute --verbose=4 "$APP_PATH"
fi

ditto "$APP_PATH" "$STAGE_DIR/FlowDock.app"
ln -s /Applications "$STAGE_DIR/Applications"

rm -f "$DMG_PATH" "${DMG_PATH}.sha256"
hdiutil create \
  -volname "FlowDock ${VERSION}" \
  -srcfolder "$STAGE_DIR" \
  -ov \
  -format UDZO \
  "$DMG_PATH" >/dev/null

DMG_SIGN_IDENTITY=""
if [[ -n "${FLOWDOCK_SIGN_IDENTITY:-}" && "${FLOWDOCK_SIGN_IDENTITY:-}" != "-" ]]; then
  DMG_SIGN_IDENTITY="$FLOWDOCK_SIGN_IDENTITY"
elif ! codesign -dvv "$APP_PATH" 2>&1 | grep -q "Signature=adhoc"; then
  DMG_SIGN_IDENTITY="$(codesign -dvv "$APP_PATH" 2>&1 | awk -F= '/^Authority=/{print $2; exit}' || true)"
fi

if [[ -n "$DMG_SIGN_IDENTITY" ]]; then
  echo "Signing DMG with identity '$DMG_SIGN_IDENTITY'..."
  codesign --force --timestamp --sign "$DMG_SIGN_IDENTITY" "$DMG_PATH"
  codesign --verify --verbose=2 "$DMG_PATH"
fi

if [[ "${FLOWDOCK_NOTARIZE:-0}" == "1" ]]; then
  echo "Submitting $DMG_PATH for Apple notarization..."
  xcrun notarytool submit "$DMG_PATH" \
    --key "$APPLE_NOTARY_KEY_PATH" \
    --key-id "$APPLE_NOTARY_KEY_ID" \
    --issuer "$APPLE_NOTARY_ISSUER_ID" \
    --wait
  xcrun stapler staple "$DMG_PATH"
  xcrun stapler validate "$DMG_PATH"
fi

SHA="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
echo "$SHA  $(basename "$DMG_PATH")" > "${DMG_PATH}.sha256"
echo "Created $DMG_PATH"
cat "${DMG_PATH}.sha256"
