#!/usr/bin/env python3
"""Download and verify a pinned Concord routing core for packaging."""
import hashlib
import os
import shutil
import sys
import tempfile
import urllib.parse
import urllib.request
from pathlib import Path

VERSION_TAG = "v0.1.1+3"
VERSION_FILE = "v0.1.1.3"
ASSETS = {
    "macos-arm64": (
        f"concord-{VERSION_FILE}-aarch64-apple-darwin",
        "63ce5f73edd5478e2ff8ca7e78c97e0e240a9b616a718733059dbdf00830b794",
    ),
    "macos-x64": (
        f"concord-{VERSION_FILE}-x86_64-apple-darwin",
        "c5d2b139020c708194d396a6fe09dbe576999c4ad122b89bb4a5cdf856fd9fb8",
    ),
}
SOURCE = f"https://github.com/concord-net/concord/tree/{urllib.parse.quote(VERSION_TAG)}"


def download(url: str, destination: Path) -> None:
    request = urllib.request.Request(url, headers={"User-Agent": "Vela-Release-Builder/2.0"})
    with urllib.request.urlopen(request, timeout=180) as response, destination.open("wb") as file:
        shutil.copyfileobj(response, file)


def main() -> None:
    if len(sys.argv) != 3 or sys.argv[1] not in ASSETS:
        raise SystemExit(f"Usage: {sys.argv[0]} <{'|'.join(ASSETS)}> <output-dir>")
    platform, directory = sys.argv[1], Path(sys.argv[2])
    asset, expected = ASSETS[platform]
    directory.mkdir(parents=True, exist_ok=True)
    cache_dir = Path(os.environ.get("VELA_CORE_CACHE", Path.home() / ".cache" / "vela-concord"))
    cache_dir.mkdir(parents=True, exist_ok=True)
    cached = cache_dir / asset

    if not cached.is_file() or hashlib.sha256(cached.read_bytes()).hexdigest() != expected:
        with tempfile.TemporaryDirectory(prefix=".concord-", dir=cache_dir) as temporary:
            tmp_bin = Path(temporary) / asset
            tag_url = urllib.parse.quote(VERSION_TAG)
            download(
                f"https://github.com/concord-net/concord/releases/download/{tag_url}/{asset}",
                tmp_bin,
            )
            digest = hashlib.sha256(tmp_bin.read_bytes()).hexdigest()
            if digest != expected:
                raise SystemExit(f"{asset}: expected SHA-256 {expected}, got {digest}")
            os.replace(tmp_bin, cached)
    print(f"{asset}: SHA-256 verified")

    with tempfile.TemporaryDirectory(prefix=".concord-stage-", dir=directory) as temporary:
        staging = Path(temporary)
        executable = "concord"
        target_bin = staging / executable
        shutil.copy2(cached, target_bin)
        target_bin.chmod(0o755)
        license_file = staging / "concord-LICENSE"
        tag_url = urllib.parse.quote(VERSION_TAG)
        try:
            download(
                f"https://raw.githubusercontent.com/concord-net/concord/{tag_url}/LICENSE",
                license_file,
            )
        except Exception:
            license_file.write_text(
                f"Concord {VERSION_TAG} is licensed under GPL-3.0-or-later.\nSource: {SOURCE}\n",
                encoding="utf-8",
            )
        (staging / "concord-source.txt").write_text(
            f"Concord {VERSION_TAG}\nSource: {SOURCE}\nSHA-256 ({asset}): {expected}\n",
            encoding="utf-8",
        )
        for name in (executable, "concord-LICENSE", "concord-source.txt"):
            os.replace(staging / name, directory / name)


if __name__ == "__main__":
    main()
