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
staging="$(mktemp -d "$output/.gale.XXXXXXXX")"
trap 'rm -rf -- "$staging"' EXIT
payload="$staging/payload"
app="$payload/Gale.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
python3 scripts/prepare-mihomo.py "$core" "$app/Contents/Resources"
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --locked --release -p gale-app --target "$target"
install -m 755 "${CARGO_TARGET_DIR:-target}/$target/release/gale" "$app/Contents/MacOS/gale"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>dev.gale.app</string>
    <key>CFBundleName</key><string>Gale</string>
    <key>CFBundleDisplayName</key><string>Gale</string>
    <key>CFBundleExecutable</key><string>gale</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleURLTypes</key><array>
        <dict>
            <key>CFBundleURLName</key><string>dev.gale.app.subscription</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>CFBundleURLSchemes</key><array><string>gale</string><string>clash</string></array>
        </dict>
    </array>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
identity="${GALE_CODESIGN_IDENTITY:--}"
codesign --force --sign "$identity" "$app/Contents/Resources/mihomo"
codesign --force --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
ln -s /Applications "$payload/Applications"
image="$output/Gale-$version-$core.dmg"
hdiutil create -quiet -format UDZO -volname "Gale" -srcfolder "$payload" "$staging/Gale.dmg"
mv -f "$staging/Gale.dmg" "$image"
shasum -a 256 "$image"
