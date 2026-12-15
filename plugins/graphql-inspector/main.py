#!/usr/bin/env python3
"""Vela official external plugin: GraphQL Request Inspector.

Detects GraphQL JSON request bodies (`query`, `operationName`, `variables`),
batched GraphQL JSON arrays, and `application/graphql` documents, returning a
clean structured summary (`operation`, `type`, `fields`, `variables`, `query`).
Zero third-party dependencies (Python 3 standard library only).
"""

from __future__ import annotations

import base64
import json
import re
import sys
from typing import Any

PLUGIN_METADATA: dict[str, Any] = {
    "id": "ext.graphql-inspector",
    "name": "GraphQL Request Inspector",
    "version": "1.2.0",
    "description": (
        "Detects GraphQL JSON request bodies and extracts operation name, "
        "operation type, root fields, variables, and formatted query."
    ),
    "hooks": ["decode_payload"],
    "content_types": ["application/json", "application/graphql"],
}

OP_HEADER_RE = re.compile(
    r"^\s*(query|mutation|subscription)\b(?:\s+([A-Za-z_][A-Za-z0-9_]*))?"
)
IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def strip_comments_and_tokenize(query: str) -> list[tuple[str, str]]:
    """Tokenize a GraphQL document into (kind, value) pairs, ignoring comments."""
    tokens: list[tuple[str, str]] = []
    i = 0
    n = len(query)
    while i < n:
        ch = query[i]
        # Whitespace or insignificant comma
        if ch in " \t\r\n,":
            i += 1
            continue
        # Line comment
        if ch == "#":
            while i < n and query[i] != "\n":
                i += 1
            continue
        # Block string """..."""
        if query[i : i + 3] == '"""':
            j = i + 3
            while j < n:
                if query[j : j + 3] == '"""' and query[j - 1] != "\\":
                    j += 3
                    break
                j += 1
            tokens.append(("STRING", query[i:j]))
            i = j
            continue
        # Quoted string "..."
        if ch == '"':
            j = i + 1
            while j < n:
                if query[j] == "\\" and j + 1 < n:
                    j += 2
                    continue
                if query[j] == '"':
                    j += 1
                    break
                j += 1
            tokens.append(("STRING", query[i:j]))
            i = j
            continue
        # Spread operator ...
        if query[i : i + 3] == "...":
            tokens.append(("SPREAD", "..."))
            i += 3
            continue
        # Punctuators
        if ch in "{}()[]:=!@$":
            tokens.append(("PUNCT", ch))
            i += 1
            continue
        # Name / keyword
        if ch.isalpha() or ch == "_":
            j = i + 1
            while j < n and (query[j].isalnum() or query[j] == "_"):
                j += 1
            tokens.append(("NAME", query[i:j]))
            i = j
            continue
        # Numbers or other literals
        j = i + 1
        while j < n and query[j] not in " \t\r\n,{}()[]:=!@$#\"":
            j += 1
        tokens.append(("LITERAL", query[i:j]))
        i = j
    return tokens


def skip_balanced(tokens: list[tuple[str, str]], idx: int, open_ch: str, close_ch: str) -> int:
    if idx >= len(tokens) or tokens[idx] != ("PUNCT", open_ch):
        return idx
    depth = 0
    while idx < len(tokens):
        tok = tokens[idx]
        if tok == ("PUNCT", open_ch):
            depth += 1
        elif tok == ("PUNCT", close_ch):
            depth -= 1
            if depth == 0:
                return idx + 1
        idx += 1
    return idx


def skip_directives(tokens: list[tuple[str, str]], idx: int) -> int:
    while idx < len(tokens) and tokens[idx] == ("PUNCT", "@"):
        idx += 1
        if idx < len(tokens) and tokens[idx][0] == "NAME":
            idx += 1
        if idx < len(tokens) and tokens[idx] == ("PUNCT", "("):
            idx = skip_balanced(tokens, idx, "(", ")")
    return idx


def extract_selection_fields(tokens: list[tuple[str, str]], open_brace_idx: int) -> tuple[list[str], int]:
    """Extract top-level field names inside a `{ ... }` selection set."""
    fields: list[str] = []
    if open_brace_idx >= len(tokens) or tokens[open_brace_idx] != ("PUNCT", "{"):
        return fields, open_brace_idx

    i = open_brace_idx + 1
    n = len(tokens)
    while i < n:
        kind, val = tokens[i]
        if kind == "PUNCT" and val == "}":
            return fields, i + 1

        if kind == "SPREAD":
            i += 1
            if i < n and tokens[i] == ("NAME", "on"):
                # Inline fragment: ... on TypeName @dir { ... }
                i += 1
                if i < n and tokens[i][0] == "NAME":
                    i += 1
                i = skip_directives(tokens, i)
                if i < n and tokens[i] == ("PUNCT", "{"):
                    sub_fields, i = extract_selection_fields(tokens, i)
                    fields.extend(sub_fields)
            elif i < n and tokens[i][0] == "NAME":
                # Named fragment spread: ...FragmentName
                fields.append(f"...{tokens[i][1]}")
                i += 1
                i = skip_directives(tokens, i)
            elif i < n and tokens[i] == ("PUNCT", "{"):
                # Anonymous inline fragment: ... @dir { ... }
                sub_fields, i = extract_selection_fields(tokens, i)
                fields.extend(sub_fields)
            continue

        if kind == "NAME":
            name = val
            i += 1
            # Handle alias: aliasName: realField
            if i < n and tokens[i] == ("PUNCT", ":"):
                i += 1
                if i < n and tokens[i][0] == "NAME":
                    name = f"{name}:{tokens[i][1]}"
                    i += 1
            fields.append(name)
            # Skip field arguments (...)
            if i < n and tokens[i] == ("PUNCT", "("):
                i = skip_balanced(tokens, i, "(", ")")
            # Skip directives @...
            i = skip_directives(tokens, i)
            # Skip nested selection set { ... }
            if i < n and tokens[i] == ("PUNCT", "{"):
                i = skip_balanced(tokens, i, "{", "}")
            continue

        i += 1

    return fields, i


def parse_operations(query: str) -> list[dict[str, Any]]:
    tokens = strip_comments_and_tokenize(query)
    ops: list[dict[str, Any]] = []
    i = 0
    n = len(tokens)

    while i < n:
        kind, val = tokens[i]
        if kind == "NAME" and val == "fragment":
            # Skip fragment definition: fragment Name on Type { ... }
            i += 1
            while i < n and tokens[i] != ("PUNCT", "{"):
                i += 1
            if i < n and tokens[i] == ("PUNCT", "{"):
                i = skip_balanced(tokens, i, "{", "}")
            continue

        if kind == "NAME" and val in ("query", "mutation", "subscription"):
            op_type = val
            op_name: str | None = None
            i += 1
            if i < n and tokens[i][0] == "NAME":
                op_name = tokens[i][1]
                i += 1
            if i < n and tokens[i] == ("PUNCT", "("):
                i = skip_balanced(tokens, i, "(", ")")
            i = skip_directives(tokens, i)
            if i < n and tokens[i] == ("PUNCT", "{"):
                fields, i = extract_selection_fields(tokens, i)
                ops.append({"type": op_type, "name": op_name, "fields": fields})
            continue

        if kind == "PUNCT" and val == "{":
            fields, i = extract_selection_fields(tokens, i)
            ops.append({"type": "query", "name": None, "fields": fields})
            continue

        i += 1

    return ops


def format_graphql_query(query: str) -> str:
    """Return cleanly indented GraphQL text when single-line or messy."""
    stripped = query.strip()
    if "\n" in stripped:
        # Preserve multi-line query while normalizing trailing whitespace
        return "\n".join(line.rstrip() for line in stripped.splitlines())

    # Pretty-print single-line minified GraphQL
    out: list[str] = []
    indent = 0
    in_string = False
    i = 0
    n = len(stripped)
    while i < n:
        ch = stripped[i]
        if ch == '"' and (i == 0 or stripped[i - 1] != "\\"):
            in_string = not in_string
            out.append(ch)
            i += 1
            continue
        if in_string:
            out.append(ch)
            i += 1
            continue
        if ch == "{":
            if out and not out[-1].endswith(" "):
                out.append(" ")
            indent += 1
            out.append("{\n" + "  " * indent)
            i += 1
            while i < n and stripped[i] in " \t":
                i += 1
            continue
        if ch == "}":
            indent = max(0, indent - 1)
            # Trim trailing spaces before newline
            while out and out[-1] == " ":
                out.pop()
            out.append("\n" + "  " * indent + "}")
            i += 1
            while i < n and stripped[i] in " \t":
                i += 1
            if i < n and stripped[i] != "}":
                out.append("\n" + "  " * indent)
            continue
        out.append(ch)
        i += 1
    return "".join(out).strip()


def inspect_single_operation(item: dict[str, Any]) -> dict[str, Any] | None:
    query = item.get("query")
    if not isinstance(query, str) or not query.strip():
        return None
    if "{" not in query or "}" not in query:
        return None

    ops = parse_operations(query)
    if not ops:
        return None

    requested_name = item.get("operationName")
    if not isinstance(requested_name, str) or not requested_name.strip():
        requested_name = None
    else:
        requested_name = requested_name.strip()

    selected = ops[0]
    if requested_name:
        for op in ops:
            if op["name"] == requested_name:
                selected = op
                break

    op_name = requested_name or selected["name"] or "anonymous"
    op_type = selected["type"]
    variables = item.get("variables")
    if variables is None:
        variables = {}

    return {
        "operation": op_name,
        "type": op_type,
        "fields": selected["fields"],
        "variables": variables,
        "query": format_graphql_query(query),
    }


def handle_decode_payload(params: dict[str, Any]) -> dict[str, Any] | None:
    payload_b64 = params.get("payload_base64")
    if not isinstance(payload_b64, str) or not payload_b64:
        return None
    try:
        raw = base64.b64decode(payload_b64)
    except Exception:
        return None

    text = raw.decode("utf-8", errors="replace").strip()
    if not text:
        return None

    content_type = str(params.get("content_type") or "").lower()

    # Handle raw application/graphql document
    if "application/graphql" in content_type and not (text.startswith("{") and '"query"' in text):
        inspected = inspect_single_operation({"query": text, "variables": {}})
        if inspected is None:
            return None
        msg_type = f"{inspected['type'].capitalize()}:{inspected['operation']}"
        return {
            "protocol": "GraphQL",
            "message_type": msg_type,
            "json": inspected,
        }

    # Handle standard JSON body or batched JSON array
    try:
        parsed = json.loads(text)
    except json.JSONDecodeError:
        return None

    if isinstance(parsed, dict):
        if "query" not in parsed:
            return None
        inspected = inspect_single_operation(parsed)
        if inspected is None:
            return None
        msg_type = f"{inspected['type'].capitalize()}:{inspected['operation']}"
        return {
            "protocol": "GraphQL",
            "message_type": msg_type,
            "json": inspected,
        }

    if isinstance(parsed, list) and parsed:
        batch: list[dict[str, Any]] = []
        for entry in parsed:
            if isinstance(entry, dict) and "query" in entry:
                inspected = inspect_single_operation(entry)
                if inspected is not None:
                    batch.append(inspected)
        if not batch:
            return None
        primary = dict(batch[0])
        primary["batch_size"] = len(batch)
        primary["batch"] = batch
        msg_type = f"Batch({len(batch)}):{primary['operation']}"
        return {
            "protocol": "GraphQL",
            "message_type": msg_type,
            "json": primary,
        }

    return None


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
