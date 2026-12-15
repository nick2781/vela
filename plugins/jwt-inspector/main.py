#!/usr/bin/env python3
"""Vela official external plugin: JWT Token Inspector.

Detects JSON Web Tokens (JWTs) inside raw text, Bearer token strings, JSON
payloads, or form-encoded payloads and decodes header, claims, human-readable
UTC timestamps (`exp`, `iat`, `nbf`, `auth_time`), and expiration status
without performing cryptographic signature verification.
Zero third-party dependencies (Python 3 standard library only).
"""

from __future__ import annotations

import base64
import json
import re
import sys
import urllib.parse
from datetime import datetime, timezone
from typing import Any

PLUGIN_METADATA: dict[str, Any] = {
    "id": "ext.jwt-inspector",
    "name": "JWT Token Inspector",
    "version": "1.2.0",
    "description": (
        "Detects JWT tokens in JSON, text, or Bearer payloads and decodes "
        "headers, claims, human-readable exp/iat timestamps, and expiration "
        "status without verifying signatures."
    ),
    "hooks": ["decode_payload"],
    "content_types": [
        "application/json",
        "text/plain",
        "application/jwt",
        "application/x-www-form-urlencoded",
    ],
}

JWT_PATTERN = re.compile(
    r"(?<![A-Za-z0-9_-])"
    r"([A-Za-z0-9_-]{8,})\.([A-Za-z0-9_-]{8,})\.([A-Za-z0-9_-]*)"
    r"(?![A-Za-z0-9_-])"
)

TIMESTAMP_CLAIMS = ("iat", "exp", "nbf", "auth_time")


def b64url_decode_json(segment: str) -> dict[str, Any] | None:
    if not segment:
        return None
    padding = "=" * (-len(segment) % 4)
    try:
        raw = base64.urlsafe_b64decode(segment + padding)
        parsed = json.loads(raw.decode("utf-8"))
    except Exception:
        return None
    return parsed if isinstance(parsed, dict) else None


def format_epoch_utc(value: Any) -> str | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        dt = datetime.fromtimestamp(float(value), tz=timezone.utc)
    except (OverflowError, OSError, ValueError):
        return None
    return dt.strftime("%Y-%m-%dT%H:%M:%SZ")


def inspect_jwt(token: str, source: str, now_ts: float) -> dict[str, Any] | None:
    parts = token.split(".")
    if len(parts) != 3:
        return None
    header = b64url_decode_json(parts[0])
    claims = b64url_decode_json(parts[1])
    if header is None or claims is None:
        return None
    # Require a recognizable JWT header marker (alg or typ) to avoid false positives
    if "alg" not in header and "typ" not in header:
        return None

    timestamps: dict[str, str] = {}
    for key in TIMESTAMP_CLAIMS:
        formatted = format_epoch_utc(claims.get(key))
        if formatted is not None:
            timestamps[key] = formatted

    exp_val = claims.get("exp")
    nbf_val = claims.get("nbf")
    expired: bool | None = None
    seconds_until_expiry: int | None = None
    status = "no_expiration"

    if not isinstance(exp_val, bool) and isinstance(exp_val, (int, float)):
        delta = int(round(float(exp_val) - now_ts))
        seconds_until_expiry = delta
        if delta <= 0:
            expired = True
            status = "expired"
        else:
            expired = False
            status = "valid"

    if (
        status != "expired"
        and not isinstance(nbf_val, bool)
        and isinstance(nbf_val, (int, float))
        and float(nbf_val) > now_ts
    ):
        status = "not_yet_valid"

    entry: dict[str, Any] = {
        "source": source,
        "header": header,
        "claims": claims,
        "timestamps": timestamps,
        "expired": expired,
        "status": status,
        "signature_present": len(parts[2]) > 0,
        "signature_verified": False,
    }
    if seconds_until_expiry is not None:
        entry["seconds_until_expiry"] = seconds_until_expiry
    return entry


def extract_from_json(value: Any, path: str, out: list[tuple[str, str]]) -> None:
    if isinstance(value, str):
        for match in JWT_PATTERN.finditer(value):
            out.append((path, match.group(0)))
    elif isinstance(value, dict):
        for k, v in value.items():
            extract_from_json(v, f"{path}.{k}", out)
    elif isinstance(value, list):
        for idx, item in enumerate(value):
            extract_from_json(item, f"{path}[{idx}]", out)


def extract_candidates(text: str, content_type: str) -> list[tuple[str, str]]:
    candidates: list[tuple[str, str]] = []
    stripped = text.strip()
    if not stripped:
        return candidates

    # 1. Structured JSON traversal for accurate field paths
    if stripped.startswith("{") or stripped.startswith("["):
        try:
            parsed = json.loads(stripped)
        except json.JSONDecodeError:
            parsed = None
        if parsed is not None:
            extract_from_json(parsed, "$", candidates)
            if candidates:
                return candidates

    # 2. Form-urlencoded bodies (e.g. OAuth token exchange / assertion)
    if "application/x-www-form-urlencoded" in content_type.lower() and "=" in stripped:
        for k, vals in urllib.parse.parse_qs(stripped, keep_blank_values=False).items():
            for v in vals:
                for match in JWT_PATTERN.finditer(v):
                    candidates.append((f"form.{k}", match.group(0)))
        if candidates:
            return candidates

    # 3. Bearer / raw text scan
    bearer_match = re.search(r"\bBearer\s+([A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*)", stripped, re.IGNORECASE)
    if bearer_match:
        candidates.append(("bearer", bearer_match.group(1)))

    for match in JWT_PATTERN.finditer(stripped):
        tok = match.group(0)
        if not any(existing_tok == tok for _, existing_tok in candidates):
            source = "raw" if stripped == tok else "text"
            candidates.append((source, tok))

    return candidates


def handle_decode_payload(params: dict[str, Any]) -> dict[str, Any] | None:
    payload_b64 = params.get("payload_base64")
    if not isinstance(payload_b64, str) or not payload_b64:
        return None
    try:
        raw = base64.b64decode(payload_b64)
    except Exception:
        return None

    text = raw.decode("utf-8", errors="replace")
    content_type = str(params.get("content_type") or "")
    candidates = extract_candidates(text, content_type)
    if not candidates:
        return None

    now_ts = datetime.now(timezone.utc).timestamp()
    decoded_tokens: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()
    for source, token in candidates:
        key = (source, token)
        if key in seen:
            continue
        seen.add(key)
        inspected = inspect_jwt(token, source, now_ts)
        if inspected is not None:
            decoded_tokens.append(inspected)

    if not decoded_tokens:
        return None

    primary = decoded_tokens[0]
    summary: dict[str, Any] = {
        "token_count": len(decoded_tokens),
        "signature_verified": False,
        "header": primary["header"],
        "claims": primary["claims"],
        "timestamps": primary["timestamps"],
        "expired": primary["expired"],
        "status": primary["status"],
        "tokens": decoded_tokens,
    }
    if "seconds_until_expiry" in primary:
        summary["seconds_until_expiry"] = primary["seconds_until_expiry"]

    return {
        "protocol": "JWT",
        "message_type": "JwtInspection",
        "json": summary,
    }


def main() -> None:
    line = sys.stdin.readline()
    if not line or not line.strip():
        return
    try:
        req = json.loads(line)
    except json.JSONDecodeError as exc:
        resp = {
            "jsonrpc": "2.0",
            "id": None,
            "error": {"code": -32700, "message": f"Parse error: {exc}"},
        }
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
        return

    req_id = req.get("id", 1)
    method = req.get("method")
    params = req.get("params") if isinstance(req.get("params"), dict) else {}

    if method == "describe":
        result: Any = PLUGIN_METADATA
    elif method == "decode_payload":
        result = handle_decode_payload(params)
    else:
        result = None

    resp = {"jsonrpc": "2.0", "id": req_id, "result": result}
    sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if __name__ == "__main__":
    main()
