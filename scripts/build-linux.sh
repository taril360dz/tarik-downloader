#!/usr/bin/env bash
set -euo pipefail
npm install
(cd src-tauri && cargo build --release --bin tarik-native-host)
mkdir -p src-tauri/resources
cp src-tauri/target/release/tarik-native-host src-tauri/resources/tarik-native-host.exe
npm run tauri:build
echo 'Installer artifacts are in src-tauri/target/release/bundle.'
