#!/usr/bin/env python3
"""Stage the pinned upstream privileged service and its installer for macOS."""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile


VERSION = "v2.8.2"
REPO = "https://github.com/clash-verge-rev/clash-verge-service-ipc"
DIGESTS = {
    "arm64": ("aarch64", "eb8384ab45f98b6e55af731ad6c459416aabdf6e2f8d1331ea4948d70447f67f"),
    "x86_64": ("x86_64", "3e972e4f5fdc85643e7ea4ffa33a90bcfec0e8cb4747637233a459cecd91f671"),
}
FILES = {
    "clash-verge-service",
    "clash-verge-service-install",
    "clash-verge-service-uninstall",
    "LICENSE",
}


def prepare(architecture, resources):
    target, digest = DIGESTS[architecture]
    asset = f"clash-verge-service-ipc-{VERSION}-{target}-apple-darwin.tar.gz"
    with tempfile.TemporaryDirectory() as staging:
        archive = Path(staging) / asset
        subprocess.run([
            "curl", "-fsSL", "--retry", "3", "--max-time", "180", "--proto", "=https",
            "-o", str(archive), f"{REPO}/releases/download/{VERSION}/{asset}",
        ], check=True)
        if hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
            raise SystemExit(f"SHA-256 mismatch for {asset}")

        with tarfile.open(archive) as bundle:
            for name in FILES:
                entry = bundle.getmember(f"./{name}")
                if not entry.isfile() or entry.size > 20 * 1024 * 1024:
                    raise SystemExit(f"Unexpected service package entry {name}")
                output = resources / ("clash-verge-service-LICENSE" if name == "LICENSE" else name)
                with bundle.extractfile(entry) as source, output.open("wb") as file:
                    shutil.copyfileobj(source, file)
                output.chmod(0o644 if name == "LICENSE" else 0o755)
        (resources / "clash-verge-service-source.txt").write_text(
            f"Clash Verge Service IPC {VERSION}\nCorresponding source: {REPO}/tree/{VERSION}\n"
            f"Release archive SHA-256: {digest}\n", encoding="utf-8")
    print(f"{asset}: SHA-256 verified")


if __name__ == "__main__":
    prepare(sys.argv[1], Path(sys.argv[2]))
