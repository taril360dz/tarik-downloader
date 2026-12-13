#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/dist"
OUT="$DIST/extensions"
mkdir -p "$DIST"
rm -rf "$OUT"
for browser in chromium firefox; do
  mkdir -p "$OUT/$browser/icons"
  cp "$ROOT/extension/"{background.js,content.js,page-hook.js,popup.js,popup.html,popup.css} "$OUT/$browser/"
  cp "$ROOT/extension/icons/icon.svg" "$OUT/$browser/icons/"
  if [[ "$browser" == chromium ]]; then manifest=manifest.chromium.json; else manifest=manifest.firefox.json; fi
  cp "$ROOT/extension/$manifest" "$OUT/$browser/manifest.json"
  (cd "$OUT/$browser" && zip -qr "$DIST/tarik-downloader-$browser-extension-v0.6.2.zip" .)
done
echo "Built extension archives in $DIST"
