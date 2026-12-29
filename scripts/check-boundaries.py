#!/usr/bin/env python3
"""Audit Cargo's actual resolved graph and UI typography token hygiene."""
import json
import pathlib
import re
import subprocess

metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1"]))
packages = {p["id"]: p for p in metadata["packages"]}
edges = {n["id"]: n["dependencies"] for n in metadata["resolve"]["nodes"]}
core = {f"vela-{name}" for name in ("domain", "plugin", "engine", "helper", "service", "config", "platform", "runtime")}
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
kit_node = next(n for n in metadata["resolve"]["nodes"] if n["id"] == kit[0]["id"])
assert "gpui-pre" in kit_node["features"], kit_node["features"]
assert "gpui-fast" not in kit_node["features"], kit_node["features"]
gpui = [p for p in packages.values() if p["name"] == "gpui"]
assert len(gpui) == 1, gpui

# Enforce unified typography tokens across vela-ui (no stray px() or .text_sm() font overrides).
ui_src = pathlib.Path(ui["manifest_path"]).parent / "src"
bad_font_re = re.compile(r"\.text_size\(px\(|\.text_(?:xs|sm|base|lg|xl)\(\)")
violations = []
for rs_file in sorted(ui_src.rglob("*.rs")):
    if rs_file.name == "tokens.rs":
        continue
    for lineno, line in enumerate(rs_file.read_text().splitlines(), 1):
        if bad_font_re.search(line):
            violations.append(f"{rs_file.relative_to(ui_src)}:{lineno}: {line.strip()}")
if violations:
    raise SystemExit("Hardcoded font sizes outside tokens.rs:\n" + "\n".join(violations))

print(
    f"Architecture boundaries passed: UI-free core crates, I/O-free UI dependencies, unified typography tokens, one gpui-kit 1.0.0 (official gpui {gpui[0]['version']})"
)
