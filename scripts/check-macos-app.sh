#!/bin/bash
# Installs the built disk image and checks that each screen opens. Intended for CI: it replaces the installed app.
set -euo pipefail
cd "$(dirname "$0")/.."
shots="${1:-shots}"
mkdir -p "$shots"
image="$(ls dist/*-macOS.dmg)"
(cd dist && shasum -a 256 -c ./*.sha256)
mount="$(mktemp -d)"
hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$image" >/dev/null
rm -rf "/Applications/HF Access Desk.app"
cp -R "$mount/HF Access Desk.app" /Applications/
hdiutil detach "$mount" >/dev/null
app="/Applications/HF Access Desk.app"
codesign --verify --strict "$app"
lipo -archs "$app/Contents/MacOS/hf-access-desk"

failed=0
open_screen() {
  local name="$1"; shift
  "$app/Contents/MacOS/hf-access-desk" "$@" > "$shots/$name.log" 2>&1 &
  local pid=$!
  sleep 5
  screencapture -x "$shots/$name.png" || echo "No screenshot for $name"
  if kill -0 $pid 2>/dev/null; then
    echo "$name: running, $(ps -o rss= -p $pid | awk '{print int($1/1024)}') MB"
    kill $pid; wait $pid 2>/dev/null || true
  else
    echo "$name: EXITED"; cat "$shots/$name.log"; failed=1
  fi
}
for page in requests details analytics settings audit setup; do
  open_screen "$page" --demo --demo-page "$page"
done
open_screen first-launch
exit $failed
