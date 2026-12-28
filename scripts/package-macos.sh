#!/bin/bash
# Builds a universal HF Access Desk disk image in dist/.
# Set CODESIGN_IDENTITY to a Developer ID and NOTARY_PROFILE to a notarytool profile for a trusted release.
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=13.0
identity="${CODESIGN_IDENTITY:--}"

[ "$(wasm-bindgen --version)" = "wasm-bindgen 0.2.130" ] || {
  echo "Install wasm-bindgen-cli 0.2.130 first." >&2
  exit 1
}
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
bundle_id="com.samanjoy.hfaccessdesk"

cargo build --locked --release -p hf-access-desk-renderer --target wasm32-unknown-unknown
mkdir -p target/renderer/app
cp -R public/. target/renderer/
wasm-bindgen target/wasm32-unknown-unknown/release/hf_access_desk_renderer.wasm \
  --target web --out-dir target/renderer/app --no-typescript

for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --features tauri/custom-protocol --target "$target"
done

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
app="$work/image/HF Access Desk.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/icon.iconset" dist
lipo -create -output "$app/Contents/MacOS/hf-access-desk" \
  target/aarch64-apple-darwin/release/hf-access-desk \
  target/x86_64-apple-darwin/release/hf-access-desk

for size in 16 32 128 256 512; do
  sips -z $size $size build/app-icon-v2.png --out "$work/icon.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z $double $double build/app-icon-v2.png --out "$work/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/icon.iconset" -o "$app/Contents/Resources/icon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>HF Access Desk</string>
  <key>CFBundleDisplayName</key><string>HF Access Desk</string>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleExecutable</key><string>hf-access-desk</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

if [ "$identity" = "-" ]; then
  codesign --force --sign - "$app"
else
  codesign --force --options runtime --timestamp --sign "$identity" "$app"
fi
codesign --verify --strict "$app"

name="HF-Access-Desk-$version-macOS.dmg"
ln -s /Applications "$work/image/Applications"
hdiutil create -volname "HF Access Desk" -srcfolder "$work/image" -fs HFS+ -format UDZO -ov "dist/$name"
if [ "$identity" != "-" ]; then
  codesign --timestamp --sign "$identity" "dist/$name"
  if [ -n "${NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "dist/$name" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "dist/$name"
  fi
fi
(cd dist && shasum -a 256 "$name" > "$name.sha256" && cat "$name.sha256")
