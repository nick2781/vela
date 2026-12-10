#!/usr/bin/env bash
set -euo pipefail

REPO="nick2781/vela"
BIN_NAME="${VELA_BIN_NAME:-vela}"

case "$(uname -s)" in
    Darwin) ;;
    *) echo "Vela CLI installer currently supports macOS (arm64 / x64)." >&2; exit 1 ;;
esac

case "$(uname -m)" in
    arm64|aarch64) ARCH="macos-arm64" ;;
    x86_64) ARCH="macos-x64" ;;
    *) echo "Unsupported macOS architecture: $(uname -m)" >&2; exit 1 ;;
esac

TAG="${VELA_VERSION:-}"
if [[ -z "$TAG" ]]; then
    LOCATION="$(curl -fsSI "https://github.com/${REPO}/releases/latest" | tr -d '\r' | awk 'tolower($1)=="location:" {print $2}')"
    TAG="${LOCATION##*/}"
fi
if [[ -z "$TAG" ]]; then
    echo "Failed to resolve latest Vela release tag." >&2
    exit 1
fi
VERSION="${TAG#v}"
ASSET="vela-cli-${VERSION}-${ARCH}"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo "Downloading ${ASSET} (${TAG})..."
curl -fsSL "${BASE_URL}/${ASSET}" -o "${TMP_DIR}/${ASSET}"
curl -fsSL "${BASE_URL}/${ASSET}.sha256" -o "${TMP_DIR}/${ASSET}.sha256"

echo "Verifying SHA-256..."
(cd "$TMP_DIR" && shasum -a 256 -c "${ASSET}.sha256")
chmod 755 "${TMP_DIR}/${ASSET}"
xattr -d com.apple.quarantine "${TMP_DIR}/${ASSET}" 2>/dev/null || true

TARGET_DIR="${VELA_INSTALL_DIR:-}"
if [[ -z "$TARGET_DIR" ]]; then
    if [[ -d "/usr/local/bin" && -w "/usr/local/bin" ]]; then
        TARGET_DIR="/usr/local/bin"
    else
        TARGET_DIR="${HOME}/.local/bin"
        mkdir -p "$TARGET_DIR"
    fi
fi

TARGET="${TARGET_DIR}/${BIN_NAME}"
mv -f "${TMP_DIR}/${ASSET}" "$TARGET"
echo "Installed: ${TARGET}"
"$TARGET" --version
case ":${PATH}:" in
    *":${TARGET_DIR}:"*) ;;
    *) echo "Note: add ${TARGET_DIR} to your PATH to run '${BIN_NAME}' from anywhere." ;;
esac
