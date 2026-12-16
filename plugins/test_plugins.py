#!/usr/bin/env python3
"""Automated stdio JSON-RPC 2.0 verification suite for Vela external SDK plugin examples.

Spawns each example plugin (Node.js, Shell, and Python 3) using the exact
command/args declared in its `plugin.toml`, verifies manifest validity,
`describe`, positive `decode_payload` / `rewrite_request` / `rewrite_response`
fixtures, and negative pass-through (`result: null`) cases.
Exits 0 only if every assertion passes.
"""

from __future__ import annotations

import base64
import json
import os
import subprocess
import sys
import time
import tomllib
from pathlib import Path
from typing import Any

PLUGINS_ROOT = Path(__file__).resolve().parent


def b64(data: str | bytes) -> str:
    raw = data.encode("utf-8") if isinstance(data, str) else data
    return base64.b64encode(raw).decode("ascii")


def b64url_json(obj: dict[str, Any]) -> str:
    raw = json.dumps(obj, separators=(",", ":")).encode("utf-8")
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode("ascii")


def make_jwt(header: dict[str, Any], claims: dict[str, Any], sig: str = "fake_sig_123") -> str:
    return f"{b64url_json(header)}.{b64url_json(claims)}.{sig}"


def load_manifest(plugin_dir: Path) -> dict[str, Any]:
    manifest_path = plugin_dir / "plugin.toml"
    assert manifest_path.is_file(), f"Missing manifest: {manifest_path}"
    with manifest_path.open("rb") as f:
        manifest = tomllib.load(f)

    for required_key in ("id", "name", "command", "hooks"):
        assert manifest.get(required_key), f"{manifest_path}: missing required field `{required_key}`"
    assert isinstance(manifest.get("args", []), list), f"{manifest_path}: `args` must be a list"
    assert isinstance(manifest["hooks"], list), f"{manifest_path}: `hooks` must be a list"
    valid_hooks = {"decode_payload", "rewrite_request", "rewrite_response"}
    assert set(manifest["hooks"]).issubset(valid_hooks), (
        f"{manifest_path}: invalid hooks {manifest['hooks']!r}"
    )

    args = manifest.get("args", [])
    entrypoint_name = args[0] if args else manifest["command"]
    entrypoint = plugin_dir / entrypoint_name
    assert entrypoint.is_file(), f"Missing entrypoint: {entrypoint}"
    assert os.access(entrypoint, os.X_OK), f"Entrypoint is not executable: {entrypoint}"

    readme = plugin_dir / "README.md"
    assert readme.is_file() and readme.stat().st_size > 50, f"Missing or empty README.md: {readme}"

    return manifest


def invoke_plugin(
    plugin_dir: Path,
    manifest: dict[str, Any],
    method: str,
    params: dict[str, Any],
    req_id: int = 1,
) -> dict[str, Any]:
    cmd = [manifest["command"], *manifest.get("args", [])]
    payload = json.dumps(
        {"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}
    ) + "\n"
    proc = subprocess.run(
        cmd,
        cwd=plugin_dir,
        input=payload,
        text=True,
        capture_output=True,
        timeout=5,
        check=False,
    )
    assert proc.returncode == 0, (
        f"{plugin_dir.name} ({method}) exited with {proc.returncode}: stderr={proc.stderr!r}"
    )
    non_empty_lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert len(non_empty_lines) == 1, (
        f"{plugin_dir.name} ({method}) must emit exactly 1 JSON line on stdout, got: {proc.stdout!r}"
    )
    resp = json.loads(non_empty_lines[0])
    assert resp.get("jsonrpc") == "2.0", f"Bad jsonrpc version: {resp}"
    assert resp.get("id") == req_id, f"Mismatched id: {resp}"
    assert "error" not in resp or resp["error"] is None, f"Unexpected RPC error: {resp}"
    return resp


def test_llm_sse_decoder() -> None:
    plugin_dir = PLUGINS_ROOT / "llm-sse-decoder"
    manifest = load_manifest(plugin_dir)

    # 1. describe
    desc = invoke_plugin(plugin_dir, manifest, "describe", {})["result"]
    assert desc["id"] == "ext.llm-sse-decoder"
    assert "decode_payload" in desc["hooks"]

    # 2. OpenAI Chat Completions stream with text + tool call + usage
    openai_sse = "\n".join(
        [
            'data: {"id":"chatcmpl-1","object":"chat.completion.chunk","model":"gpt-4o","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello "},"finish_reason":null}]}',
            "",
            'data: {"id":"chatcmpl-1","object":"chat.completion.chunk","model":"gpt-4o","choices":[{"index":0,"delta":{"content":"Vela!"},"finish_reason":null}]}',
            "",
            'data: {"id":"chatcmpl-1","object":"chat.completion.chunk","model":"gpt-4o","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"get_weather","arguments":"{\\"city\\":"}}]},"finish_reason":null}]}',
            "",
            'data: {"id":"chatcmpl-1","object":"chat.completion.chunk","model":"gpt-4o","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\\"Tokyo\\"}"}}]},"finish_reason":"tool_calls"}]}',
            "",
            'data: {"id":"chatcmpl-1","object":"chat.completion.chunk","model":"gpt-4o","choices":[],"usage":{"prompt_tokens":18,"completion_tokens":12,"total_tokens":30}}',
            "",
            "data: [DONE]",
            "",
        ]
    )
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://api.openai.com/v1/chat/completions",
            "host": "api.openai.com",
            "path": "/v1/chat/completions",
            "content_type": "text/event-stream; charset=utf-8",
            "payload_base64": b64(openai_sse),
        },
    )["result"]
    assert res["protocol"] == "LLM-SSE"
    data = res["json"]
    assert data["provider"] == "openai"
    assert data["model"] == "gpt-4o"
    assert data["assistant_text"] == "Hello Vela!"
    assert data["chunk_count"] == 5
    assert data["usage"]["total_tokens"] == 30
    assert len(data["tool_calls"]) == 1
    assert data["tool_calls"][0] == {
        "id": "call_abc",
        "name": "get_weather",
        "arguments": {"city": "Tokyo"},
    }

    # 3. Anthropic Messages SSE stream with text + tool_use + usage
    anthropic_sse = "\n".join(
        [
            "event: message_start",
            'data: {"type":"message_start","message":{"id":"msg_1","model":"claude-3-7-sonnet-20250219","usage":{"input_tokens":42}}}',
            "",
            "event: content_block_start",
            'data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}',
            "",
            "event: content_block_delta",
            'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking status..."}}',
            "",
            "event: content_block_start",
            'data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_01","name":"vela_status","input":{}}}',
            "",
            "event: content_block_delta",
            'data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\\"verbose\\":true}"}}',
            "",
            "event: message_delta",
            'data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":15}}',
            "",
            "event: message_stop",
            'data: {"type":"message_stop"}',
            "",
        ]
    )
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://api.anthropic.com/v1/messages",
            "host": "api.anthropic.com",
            "path": "/v1/messages",
            "content_type": "text/event-stream",
            "payload_base64": b64(anthropic_sse),
        },
    )["result"]
    data = res["json"]
    assert data["provider"] == "anthropic"
    assert data["model"] == "claude-3-7-sonnet-20250219"
    assert data["assistant_text"] == "Checking status..."
    assert data["usage"] == {"input_tokens": 42, "output_tokens": 15, "total_tokens": 57}
    assert data["chunk_count"] == 7
    assert data["tool_calls"] == [
        {"id": "toolu_01", "name": "vela_status", "arguments": {"verbose": True}}
    ]

    # 4. Gemini streamGenerateContent SSE stream
    gemini_sse = "\n".join(
        [
            'data: {"candidates":[{"content":{"role":"model","parts":[{"text":"Gemini "}]}}],"modelVersion":"gemini-2.5-pro"}',
            "",
            'data: {"candidates":[{"content":{"role":"model","parts":[{"text":"rocks!"},{"functionCall":{"name":"lookup_dns","args":{"host":"vela.dev"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":6,"totalTokenCount":16},"modelVersion":"gemini-2.5-pro"}',
            "",
        ]
    )
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse",
            "host": "generativelanguage.googleapis.com",
            "path": "/v1beta/models/gemini-2.5-pro:streamGenerateContent",
            "content_type": "text/event-stream",
            "payload_base64": b64(gemini_sse),
        },
    )["result"]
    data = res["json"]
    assert data["provider"] == "gemini"
    assert data["model"] == "gemini-2.5-pro"
    assert data["assistant_text"] == "Gemini rocks!"
    assert data["chunk_count"] == 2
    assert data["usage"] == {"prompt_tokens": 10, "completion_tokens": 6, "total_tokens": 16}
    assert len(data["tool_calls"]) == 1
    assert data["tool_calls"][0]["name"] == "lookup_dns"
    assert data["tool_calls"][0]["arguments"] == {"host": "vela.dev"}

    # 5. Non-LLM SSE stream returns null
    plain_sse = "event: ping\ndata: {\"tick\": 1}\n\n"
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "text/event-stream",
            "payload_base64": b64(plain_sse),
        },
    )["result"]
    assert res is None, f"Expected null for non-LLM SSE, got {res}"
    print("[PASS] plugins/llm-sse-decoder")


def test_jwt_inspector() -> None:
    plugin_dir = PLUGINS_ROOT / "jwt-inspector"
    manifest = load_manifest(plugin_dir)

    # 1. describe
    desc = invoke_plugin(plugin_dir, manifest, "describe", {})["result"]
    assert desc["id"] == "ext.jwt-inspector"
    assert "decode_payload" in desc["hooks"]

    now = int(time.time())
    valid_jwt = make_jwt(
        {"alg": "RS256", "typ": "JWT", "kid": "key-2026"},
        {"sub": "user_42", "iss": "https://auth.example.com", "iat": now - 60, "exp": now + 3600},
    )
    expired_jwt = make_jwt(
        {"alg": "HS256", "typ": "JWT"},
        {"sub": "user_old", "iat": 1700000000, "exp": 1700003600},
    )

    # 2. JSON response containing multiple JWTs
    json_payload = json.dumps(
        {
            "token_type": "Bearer",
            "access_token": valid_jwt,
            "previous_token": expired_jwt,
        }
    )
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://auth.example.com/oauth/token",
            "content_type": "application/json",
            "payload_base64": b64(json_payload),
        },
    )["result"]
    assert res["protocol"] == "JWT"
    data = res["json"]
    assert data["token_count"] == 2
    assert data["signature_verified"] is False
    assert data["status"] == "valid"
    assert data["expired"] is False
    assert data["header"]["alg"] == "RS256"
    assert data["claims"]["sub"] == "user_42"
    assert data["timestamps"]["exp"].endswith("Z")
    assert data["timestamps"]["iat"].endswith("Z")
    assert data["tokens"][0]["source"] == "$.access_token"
    assert data["tokens"][1]["source"] == "$.previous_token"
    assert data["tokens"][1]["status"] == "expired"
    assert data["tokens"][1]["expired"] is True
    assert data["tokens"][1]["timestamps"]["iat"] == "2023-11-14T22:13:20Z"
    assert data["tokens"][1]["timestamps"]["exp"] == "2023-11-14T23:13:20Z"

    # 3. Bearer text payload
    res_bearer = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "text/plain",
            "payload_base64": b64(f"Authorization: Bearer {expired_jwt}"),
        },
    )["result"]
    assert res_bearer["json"]["tokens"][0]["source"] == "bearer"
    assert res_bearer["json"]["expired"] is True

    # 4. Non-JWT JSON returns null
    res_none = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "application/json",
            "payload_base64": b64('{"ok": true, "version": "1.2.0"}'),
        },
    )["result"]
    assert res_none is None, f"Expected null for non-JWT JSON, got {res_none}"
    print("[PASS] plugins/jwt-inspector")


def test_graphql_inspector() -> None:
    plugin_dir = PLUGINS_ROOT / "graphql-inspector"
    manifest = load_manifest(plugin_dir)

    # 1. describe
    desc = invoke_plugin(plugin_dir, manifest, "describe", {})["result"]
    assert desc["id"] == "ext.graphql-inspector"
    assert "decode_payload" in desc["hooks"]

    # 2. Named mutation with variables & aliases
    gql_mutation = {
        "operationName": "CreateOrder",
        "variables": {"input": {"sku": "VELA-PRO", "qty": 2}},
        "query": (
            "mutation CreateOrder($input: OrderInput!) { "
            "order: createOrder(input: $input) { id status total } "
            "viewer { id } "
            "}"
        ),
    }
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://api.example.com/graphql",
            "content_type": "application/json",
            "payload_base64": b64(json.dumps(gql_mutation)),
        },
    )["result"]
    assert res["protocol"] == "GraphQL"
    assert res["message_type"] == "Mutation:CreateOrder"
    data = res["json"]
    assert data["operation"] == "CreateOrder"
    assert data["type"] == "mutation"
    assert data["fields"] == ["order:createOrder", "viewer"]
    assert data["variables"] == {"input": {"sku": "VELA-PRO", "qty": 2}}
    assert "\n" in data["query"], "Minified single-line query should be cleanly formatted"

    # 3. Shorthand anonymous query with comments & fragment spread
    shorthand_gql = {
        "query": "# fetch user\n{\n  user(id: \"42\") {\n    ...UserFields\n  }\n}\nfragment UserFields on User { id name }"
    }
    res_short = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "application/json",
            "payload_base64": b64(json.dumps(shorthand_gql)),
        },
    )["result"]
    short_data = res_short["json"]
    assert short_data["operation"] == "anonymous"
    assert short_data["type"] == "query"
    assert short_data["fields"] == ["user"]
    assert short_data["variables"] == {}

    # 4. Batched GraphQL request
    batch_gql = [
        {"operationName": "GetProfile", "query": "query GetProfile { me { id } }"},
        {"operationName": "GetFlags", "query": "query GetFlags { flags { key enabled } }"},
    ]
    res_batch = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "application/json",
            "payload_base64": b64(json.dumps(batch_gql)),
        },
    )["result"]
    assert res_batch["json"]["batch_size"] == 2
    assert res_batch["json"]["operation"] == "GetProfile"
    assert res_batch["json"]["batch"][1]["operation"] == "GetFlags"

    # 5. Ordinary non-GraphQL JSON returns null
    res_none = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "application/json",
            "payload_base64": b64('{"query": "not graphql just a search term"}'),
        },
    )["result"]
    assert res_none is None, f"Expected null for non-GraphQL JSON, got {res_none}"
    print("[PASS] plugins/graphql-inspector")


def test_header_tagger_node() -> None:
    plugin_dir = PLUGINS_ROOT / "header-tagger-node"
    manifest = load_manifest(plugin_dir)

    # 1. describe
    desc = invoke_plugin(plugin_dir, manifest, "describe", {})["result"]
    assert desc["id"] == "ext.header-tagger-node"
    assert desc["runtime"] == "node"
    assert set(desc["hooks"]) == {"decode_payload", "rewrite_request", "rewrite_response"}

    # 2. decode_payload positive
    res = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "method": "POST",
            "url": "https://api.example.com/kv",
            "content_type": "application/x-vela-kv; charset=utf-8",
            "payload_base64": b64("env=staging;region=tokyo;flag=on"),
        },
    )["result"]
    assert res["protocol"] == "VelaKV"
    assert res["message_type"] == "KeyValuePayload"
    assert res["json"]["field_count"] == 3
    assert res["json"]["fields"] == {"env": "staging", "region": "tokyo", "flag": "on"}

    # 3. decode_payload negative pass-through
    res_none = invoke_plugin(
        plugin_dir,
        manifest,
        "decode_payload",
        {
            "content_type": "application/json",
            "payload_base64": b64('{"ok": true}'),
        },
    )["result"]
    assert res_none is None, f"Expected null for non-kv payload, got {res_none}"

    # 4. rewrite_request positive & opt-out pass-through
    req_rw = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_request",
        {
            "method": "GET",
            "url": "https://api.example.com/v1/health",
            "headers": {"accept": "application/json"},
            "body_base64": "",
        },
    )["result"]
    assert req_rw["set_headers"]["X-Vela-SDK-Plugin"] == "header-tagger-node"
    assert req_rw["set_headers"]["X-Vela-SDK-Runtime"] == "node"

    req_skip = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_request",
        {
            "method": "GET",
            "url": "https://api.example.com/v1/health",
            "headers": {"X-Vela-Skip-Tagger": "1"},
            "body_base64": "",
        },
    )["result"]
    assert req_skip is None

    # 5. rewrite_response positive & opt-out pass-through
    res_rw = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_response",
        {
            "status": 200,
            "headers": {"content-type": "application/json"},
            "body_base64": b64('{"ok":true}'),
        },
    )["result"]
    assert res_rw["set_headers"]["X-Vela-Tagged-By"] == "ext.header-tagger-node"
    assert "X-Powered-By" in res_rw["del_headers"]

    res_skip = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_response",
        {
            "status": 200,
            "headers": {"x-vela-skip-tagger": "1"},
            "body_base64": "",
        },
    )["result"]
    assert res_skip is None
    print("[PASS] plugins/header-tagger-node (Node.js)")


def test_echo_rewriter_shell() -> None:
    plugin_dir = PLUGINS_ROOT / "echo-rewriter-shell"
    manifest = load_manifest(plugin_dir)

    # 1. describe
    desc = invoke_plugin(plugin_dir, manifest, "describe", {}, req_id=7)["result"]
    assert desc["id"] == "ext.echo-rewriter-shell"
    assert desc["runtime"] == "shell"
    assert desc["hooks"] == ["rewrite_request", "rewrite_response"]

    # 2. rewrite_request positive & opt-out
    req_rw = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_request",
        {"method": "GET", "url": "https://api.example.com/", "headers": {}},
        req_id=8,
    )["result"]
    assert req_rw == {"set_headers": {"X-Vela-Shell-Hook": "request"}}

    req_skip = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_request",
        {"method": "GET", "url": "https://api.example.com/", "headers": {"X-Vela-Skip-Shell": "1"}},
        req_id=9,
    )["result"]
    assert req_skip is None

    # 3. rewrite_response positive & opt-out
    res_rw = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_response",
        {"status": 200, "headers": {}},
        req_id=10,
    )["result"]
    assert res_rw == {"set_headers": {"X-Vela-Shell-Hook": "response"}}

    res_skip = invoke_plugin(
        plugin_dir,
        manifest,
        "rewrite_response",
        {"status": 200, "headers": {"x-vela-skip-shell": "1"}},
        req_id=11,
    )["result"]
    assert res_skip is None
    print("[PASS] plugins/echo-rewriter-shell (POSIX Shell)")


def main() -> int:
    tests = [
        test_header_tagger_node,
        test_echo_rewriter_shell,
        test_llm_sse_decoder,
        test_jwt_inspector,
        test_graphql_inspector,
    ]
    for fn in tests:
        fn()
    print(f"All {len(tests)} multi-language Vela SDK plugin suites passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
