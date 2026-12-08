#!/usr/bin/env python3
"""Fetch a pinned, verified Mihomo release binary for local packaging or tests."""
import argparse
import gzip
import hashlib
import io
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile


VERSION = "v1.19.34"
ASSETS = {
    "macos-arm64": ("darwin-arm64", "gz", "1a7a20eca63fbbaec90137717465bfde488d0db2a3a79b8fadebf9b2545b6e4c"),
    "macos-x64": ("darwin-amd64-compatible", "gz", "703bceaa494732fa456f47e6ac2f06bf0bc5593d4c927d5f61e10f1a31039c37"),
    "windows-x64": ("windows-amd64-v1", "zip", "703e325bfeee582f874b06d054eaae55ab7c194645d1835411685aafa85da5ea"),
}
SOURCE = f"https://github.com/MetaCubeX/mihomo/tree/{VERSION}"


def download(url, destination):
    subprocess.run(
        ["curl", "-fL", "--retry", "3", "--max-time", "180", "--proto", "=https", "-sS", "-o", str(destination), url],
        check=True,
    )


def prepare(target, directory):
    platform, extension, digest = ASSETS[target]
    asset = f"mihomo-{platform}-{VERSION}.{extension}"
    directory.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".mihomo-", dir=directory) as temporary:
        staging = Path(temporary)
        archive = staging / asset
        download(f"https://github.com/MetaCubeX/mihomo/releases/download/{VERSION}/{asset}", archive)
        contents = archive.read_bytes()
        if hashlib.sha256(contents).hexdigest() != digest:
            raise SystemExit(f"SHA-256 mismatch for {asset}")

        if extension == "gz":
            executable = "mihomo"
            binary = gzip.decompress(contents)
        else:
            executable = "mihomo.exe"
            with zipfile.ZipFile(io.BytesIO(contents)) as zipped:
                executables = [name for name in zipped.namelist() if name.lower().endswith(".exe")]
                if len(executables) != 1:
                    raise SystemExit(f"Expected one executable in {asset}")
                binary = zipped.read(executables[0])

        path = staging / executable
        path.write_bytes(binary)
        path.chmod(0o755)
        download(f"https://raw.githubusercontent.com/MetaCubeX/mihomo/{VERSION}/LICENSE", staging / "mihomo-LICENSE")
        (staging / "mihomo-source.txt").write_text(
            f"Mihomo {VERSION}\nCorresponding source: {SOURCE}\nRelease archive SHA-256: {digest}\n",
            encoding="utf-8",
        )
        for name in (executable, "mihomo-LICENSE", "mihomo-source.txt"):
            os.replace(staging / name, directory / name)
    print(f"{asset}: SHA-256 verified")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=ASSETS)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    prepare(args.target, args.output)
