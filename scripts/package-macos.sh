#!/usr/bin/env bash
set -euo pipefail

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"
arch="${1:-$(uname -m)}"
case "$arch" in
    arm64) target=aarch64-apple-darwin; core=macos-arm64 ;;
    x86_64) target=x86_64-apple-darwin; core=macos-x64 ;;
    *) echo "Unsupported macOS architecture: $arch" >&2; exit 2 ;;
esac
output="${2:-$repo/dist}"
mkdir -p "$output"
output="$(cd -- "$output" && pwd)"
version="$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"
staging="$(mktemp -d "$output/.vela.XXXXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
payload="$staging/payload"
app="$payload/Vela.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
iconset="$staging/Vela.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" assets/macos/vela-app.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" assets/macos/vela-app.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Vela.icns"
python3 scripts/prepare-mihomo.py "$core" "$app/Contents/Resources"
python3 scripts/prepare-macos-service.py "$arch" "$app/Contents/Resources"
if [[ "$arch" == "$(uname -m)" ]]; then
    "$app/Contents/Resources/mihomo" -v
fi
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --locked --release -p vela-app --target "$target"
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/vela" "$app/Contents/MacOS/vela"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>dev.vela.app</string>
    <key>CFBundleName</key><string>Vela</string>
    <key>CFBundleDisplayName</key><string>Vela</string>
    <key>CFBundleIconFile</key><string>Vela.icns</string>
    <key>CFBundleExecutable</key><string>vela</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleURLTypes</key><array>
        <dict>
            <key>CFBundleURLName</key><string>dev.vela.app.subscription</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>CFBundleURLSchemes</key><array><string>vela</string><string>gale</string><string>clash</string></array>
        </dict>
    </array>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
identity="${VELA_CODESIGN_IDENTITY:--}"
codesign --force --sign "$identity" "$app/Contents/Resources/mihomo"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service-install"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service-uninstall"
codesign --force --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
ln -s /Applications "$payload/Applications"
image="$output/Vela-$version-$core.dmg"
hdiutil create -quiet -format UDZO -volname "Vela" -srcfolder "$payload" "$staging/Vela.dmg"
mv -f "$staging/Vela.dmg" "$image"
(cd "$output" && shasum -a 256 "$(basename "$image")" > "$(basename "$image").sha256")
cat "$image.sha256"
