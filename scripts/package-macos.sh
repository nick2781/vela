#!/usr/bin/env bash
set -euo pipefail

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"
arch="${1:-$(uname -m)}"
case "$arch" in
    arm64) target=aarch64-apple-darwin; core=macos-arm64; clang_arch=arm64 ;;
    x86_64) target=x86_64-apple-darwin; core=macos-x64; clang_arch=x86_64 ;;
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
dash_app="$app/Contents/Helpers/Vela Dashboard.app"
mkdir -p \
    "$app/Contents/MacOS" \
    "$app/Contents/Resources" \
    "$app/Contents/Frameworks" \
    "$dash_app/Contents/MacOS" \
    "$dash_app/Contents/Resources"

build_icns() {
    local src="$1"
    local out_icns="$2"
    local name="$3"
    local iconset="$staging/${name}.iconset"
    mkdir -p "$iconset"
    for size in 16 32 128 256 512; do
        sips -z "$size" "$size" "$src" --out "$iconset/icon_${size}x${size}.png" >/dev/null
        sips -z "$((size * 2))" "$((size * 2))" "$src" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
    done
    iconutil -c icns "$iconset" -o "$out_icns"
}

build_icns "assets/macos/vela-app.png" "$app/Contents/Resources/Vela.icns" "Vela"
build_icns "assets/macos/vela-app-dark.png" "$app/Contents/Resources/VelaDark.icns" "VelaDark"
build_icns "assets/macos/vela-dashboard.png" "$dash_app/Contents/Resources/VelaDashboard.icns" "VelaDashboard"
build_icns "assets/macos/vela-dashboard-dark.png" "$dash_app/Contents/Resources/VelaDashboardDark.icns" "VelaDashboardDark"

python3 scripts/prepare-mihomo.py "$core" "$app/Contents/Resources"
python3 scripts/prepare-macos-service.py "$arch" "$app/Contents/Resources"
mkdir -p "$app/Contents/Resources/plugins"
for official_plugin in llm-sse-decoder jwt-inspector graphql-inspector; do
    if [[ -d "plugins/$official_plugin" ]]; then
        mkdir -p "$app/Contents/Resources/plugins/$official_plugin"
        for src_file in "plugins/$official_plugin"/*; do
            [[ -f "$src_file" ]] || continue
            case "$(basename "$src_file")" in
                .DS_Store|*.pyc) continue ;;
            esac
            cp -p "$src_file" "$app/Contents/Resources/plugins/$official_plugin/"
        done
    fi
done
if [[ "$arch" == "$(uname -m)" ]]; then
    "$app/Contents/Resources/mihomo" -v
fi

MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --locked --release -p vela-app --lib --target "$target"
dylib_src="${CARGO_TARGET_DIR:-target}/$target/release/libvela_desktop.dylib"
dylib_dst="$app/Contents/Frameworks/libvela_desktop.dylib"
install -m 755 "$dylib_src" "$dylib_dst"
install_name_tool -id "@rpath/libvela_desktop.dylib" "$dylib_dst"

cat > "$staging/launcher.c" <<'EOF'
#include <stdint.h>
extern int32_t vela_desktop_main(uint8_t dashboard);
int main(void) {
    return (int)vela_desktop_main(VELA_DASHBOARD_MODE);
}
EOF

clang -arch "$clang_arch" -mmacosx-version-min=13.0 -O2 \
    -DVELA_DASHBOARD_MODE=0 \
    "$staging/launcher.c" \
    "$dylib_dst" \
    -Wl,-rpath,@executable_path/../Frameworks \
    -o "$app/Contents/MacOS/vela"

clang -arch "$clang_arch" -mmacosx-version-min=13.0 -O2 \
    -DVELA_DASHBOARD_MODE=1 \
    "$staging/launcher.c" \
    "$dylib_dst" \
    -Wl,-rpath,@executable_path/../../../../Frameworks \
    -o "$dash_app/Contents/MacOS/vela-dashboard"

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

cat > "$dash_app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleIdentifier</key><string>dev.vela.app.dashboard</string>
    <key>CFBundleName</key><string>Vela Dashboard</string>
    <key>CFBundleDisplayName</key><string>Vela Dashboard</string>
    <key>CFBundleIconFile</key><string>VelaDashboard.icns</string>
    <key>CFBundleExecutable</key><string>vela-dashboard</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF

plutil -lint "$app/Contents/Info.plist"
plutil -lint "$dash_app/Contents/Info.plist"

MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --locked --release -p vela-cli --bin vela-cli --target "$target"
cli_built="${CARGO_TARGET_DIR:-target}/$target/release/vela-cli"
install -m 755 "$cli_built" "$app/Contents/MacOS/vela-cli"

identity="${VELA_CODESIGN_IDENTITY:--}"
codesign --force --sign "$identity" "$dylib_dst"
codesign --force --sign "$identity" "$app/Contents/MacOS/vela-cli"
codesign --force --sign "$identity" "$app/Contents/Resources/mihomo"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service-install"
codesign --force --sign "$identity" "$app/Contents/Resources/clash-verge-service-uninstall"
codesign --force --sign "$identity" "$dash_app/Contents/MacOS/vela-dashboard"
codesign --force --sign "$identity" "$dash_app"
codesign --force --sign "$identity" "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$payload/Applications"
image="$output/Vela-$version-$core.dmg"
hdiutil create -quiet -format UDZO -volname "Vela" -srcfolder "$payload" "$staging/Vela.dmg"
mv -f "$staging/Vela.dmg" "$image"

if [[ -n "${VELA_NOTARY_PROFILE:-}" ]]; then
    xcrun notarytool submit "$image" --keychain-profile "$VELA_NOTARY_PROFILE" --wait
    xcrun stapler staple "$image"
fi

(cd "$output" && shasum -a 256 "$(basename "$image")" > "$(basename "$image").sha256")
cat "$image.sha256"

cli_bin="$output/vela-cli-$version-$core"
install -m 755 "$cli_built" "$cli_bin"
codesign --force --sign "$identity" "$cli_bin"
(cd "$output" && shasum -a 256 "$(basename "$cli_bin")" > "$(basename "$cli_bin").sha256")
cat "$cli_bin.sha256"
