#!/usr/bin/env python3
"""Reference Vela External Plugin (JSON-RPC 2.0 over stdin/stdout)."""

import base64
import json
import sys


def handle_decode(params: dict) -> dict:
    raw = base64.b64decode(params.get("payload_base64", ""))
    text = raw.decode("utf-8", errors="replace")
    fields = {}
    for pair in text.split(";"):
        if "=" in pair:
            k, v = pair.split("=", 1)
            fields[k.strip()] = v.strip()
    return {
        "protocol": "VelaCustom",
        "message_type": "KeyValueFrame",
        "json": {
            "byte_length": len(raw),
            "fields": fields,
            "raw_preview": text[:256],
        },
    }


def handle_rewrite_response(params: dict) -> dict | None:
    headers = params.get("headers") or {}
    ct = ""
    for k, v in headers.items():
        if k.lower() == "content-type":
            ct = v.lower()
            break
    if "application/x-vela-custom" not in ct:
        return None
    return {
        "set_headers": {
            "X-Vela-Example-Plugin": "custom-header-decoder",
        }
    }


def main() -> None:
    line = sys.stdin.readline().strip()
    if not line:
        return
    req = json.loads(line)
    method = req.get("method")
    params = req.get("params") or {}

    if method == "decode_payload":
        result = handle_decode(params)
    elif method == "rewrite_response":
        result = handle_rewrite_response(params)
    else:
        result = None

    resp = {"jsonrpc": "2.0", "id": req.get("id", 1), "result": result}
    sys.stdout.write(json.dumps(resp) + "\n")


if __name__ == "__main__":
    main()
