#!/usr/bin/env python3
"""Audit Cargo's actual resolved graph, including target-specific dependencies."""
import json
import subprocess

metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1"]))
packages = {p["id"]: p for p in metadata["packages"]}
edges = {n["id"]: n["dependencies"] for n in metadata["resolve"]["nodes"]}
core = {f"vela-{name}" for name in ("domain", "plugin", "mihomo", "service", "config", "platform", "runtime")}
for package in packages.values():
    if package["name"] not in core:
        continue
    pending, seen = [package["id"]], set()
    while pending:
        node = pending.pop()
        if node in seen:
            continue
        seen.add(node)
        name = packages[node]["name"]
        if name.startswith("gpui"):
            raise SystemExit(f"UI dependency in {package['name']}: {name}")
        pending.extend(edges.get(node, []))

ui = next(p for p in packages.values() if p["name"] == "vela-ui")
assert {d["name"] for d in ui["dependencies"]} <= {"vela-domain", "vela-runtime", "gpui-kit"}
kit = [p for p in packages.values() if p["name"] == "gpui-kit"]
assert len(kit) == 1 and kit[0]["version"] == "1.0.0", kit
fast = [p for p in packages.values() if p["name"] == "gpui-fast"]
assert len(fast) == 1, fast
legacy = [p for p in packages.values() if p["name"] in ("gpui", "gpui-pre", "gpui_platform")]
assert not legacy, legacy
print(
    f"Architecture boundaries passed: UI-free core crates, I/O-free UI dependencies, one gpui-kit 1.0.0 (gpui-fast {fast[0]['version']})"
)
