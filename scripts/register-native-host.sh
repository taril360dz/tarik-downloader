#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
HOST="$ROOT/src-tauri/target/release/tarik-native-host"
if [[ ! -x "$HOST" ]]; then echo "Build first: cd src-tauri && cargo build --release --bin tarik-native-host" >&2; exit 1; fi
EXT_ID="${CHROME_EXTENSION_ID:-}"; FIREFOX_ID="tariks-downloader@local"
install_manifest() {
  local dir="$1" name="$2" json="$3"
  mkdir -p "$dir"; printf '%s\n' "$json" > "$dir/$name.json"
}
CHROME_JSON="$(python3 -c 'import json,sys; print(json.dumps({"name":"com.tarik.downloader","description":"Tarik Downloader native messaging host","path":sys.argv[1],"type":"stdio","allowed_origins":["chrome-extension://'+sys.argv[2]+'/" ] if sys.argv[2] else []}))' "$HOST" "$EXT_ID")"
FIREFOX_JSON="$(python3 -c 'import json,sys; print(json.dumps({"name":"com.tarik.downloader","description":"Tarik Downloader native messaging host","path":sys.argv[1],"type":"stdio","allowed_extensions":["tariks-downloader@local"]}))' "$HOST")"
install_manifest "$HOME/.config/google-chrome/NativeMessagingHosts" com.tarik.downloader "$CHROME_JSON"
install_manifest "$HOME/.config/chromium/NativeMessagingHosts" com.tarik.downloader "$CHROME_JSON"
install_manifest "$HOME/.mozilla/native-messaging-hosts" com.tarik.downloader "$FIREFOX_JSON"
echo "Native messaging manifests installed. Set CHROME_EXTENSION_ID to your unpacked extension ID and rerun for Chrome/Chromium."
