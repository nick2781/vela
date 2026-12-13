# Vela Plugin Architecture & Developer Guide

Everything in Vela is modeled as a **Plugin** — both the official capabilities bundled with Vela and custom plugins you install locally. Toggling a plugin enables or disables both its runtime pipeline behavior and its UI entry points:

- **Built-in Plugins (Official, In-Process Rust)**
  - `vela.capture` — HTTPS/SSE/WebSocket MITM capture proxy, breakpoints, throttling (core capture foundation).
  - `vela.routing` — Policy-based outbound routing, proxy groups, TUN mode, DNS & YAML profiles. Disable to run Vela purely as a traffic analyzer.
  - `vela.diagnostics` — Egress IP/ASN audit, DNS stream/queries, and endpoint reachability probes (`Connectivity` view).
  - `vela.rules.yaml` — Declarative YAML Rule Packs (`~/.vela/rules.d/*.yaml` + ephemeral Agent TTL packs) with regex/structured matchers, request/response rewrite, RFC 7396 `json_patch`, and Map Local mocking (`Rewrite & Mock` view).
  - `vela.decoder.protobuf` — Pure-Rust `.proto` compiler (`protox` + `prost-reflect`, zero external `protoc`) for gRPC and HTTP+Protobuf decoding and live binary `json_patch` rewriting (`Protobuf Schemas` view).
- **Custom Plugins (External JSON-RPC 2.0, `ext.*`)**
  - Out-of-process plugins in `~/.vela/plugins/<plugin-dir>/` written in any language (Python, Node.js, Rust, Go, Shell).

---

## Quick Start: Creating & Installing an External Plugin

### 1. Generate a Scaffold

```bash
vela plugin new my-decoder --lang python --install
```

Or install an existing plugin directory (use `--link` for live local development without re-copying):

```bash
vela plugin install ./examples/plugins/custom-header-decoder --link
vela plugin list
vela plugin test ext.custom-header-decoder --method decode_payload --input '{"content_type":"application/x-custom","payload_base64":"aGVsbG8="}'
```

### 2. Directory Structure & `plugin.toml`

Every external plugin lives in a directory containing `plugin.toml`:

```toml
id = "ext.custom-header-decoder"
name = "Custom Header & Payload Decoder"
version = "0.1.0"
description = "Decodes custom binary payloads and tags matched responses"
command = "python3"
args = ["plugin.py"]
hooks = ["decode_payload", "rewrite_request", "rewrite_response"]
content_types = ["application/x-custom", "application/octet-stream"]
timeout_ms = 2000
```

| Field | Required | Description |
| --- | --- | --- |
| `id` | Yes | Unique plugin identifier (automatically prefixed with `ext.` if omitted). |
| `name` | Yes | Human-readable display name shown in UI & CLI. |
| `version` | No | SemVer string (defaults to `"0.1.0"`). |
| `command` | Yes | Executable to spawn (e.g., `python3`, `node`, `./my-plugin-bin`). |
| `args` | No | Command-line arguments passed to `command` (resolved with CWD = plugin directory). |
| `hooks` | Yes | Any subset of `decode_payload`, `rewrite_request`, `rewrite_response`. |
| `content_types` | No | Substring filters for `decode_payload`. Empty means match all payloads. |
| `timeout_ms` | No | Hard timeout in milliseconds (`100..=30000`, default `2000`). Slow processes are terminated automatically. |

---

## JSON-RPC 2.0 Wire Contract (stdin / stdout)

Vela writes a single newline-delimited JSON-RPC 2.0 request to `stdin` and reads a single JSON-RPC 2.0 response line from `stdout`.

### Hook: `decode_payload`

**Request `params`:**
```json
{
  "method": "POST",
  "url": "https://api.example.com/v1/rpc",
  "host": "api.example.com",
  "path": "/v1/rpc",
  "content_type": "application/x-custom",
  "payload_base64": "eyJvaSI6dHJ1ZX0="
}
```

**Response `result`** (return `null` if not applicable):
```json
{
  "protocol": "CustomRPC",
  "message_type": "OrderPayload",
  "json": { "order_id": 42, "status": "paid" }
}
```

### Hook: `rewrite_request`

**Request `params`:** `{ "method", "url", "host", "path", "headers", "body_base64" }`

**Response `result`** (all fields optional; return `null` to leave unchanged):
```json
{
  "url": "https://staging.example.com/v1/rpc",
  "set_headers": { "X-Debug-Plugin": "1" },
  "del_headers": ["X-Internal-Only"],
  "body": "{\"override\":true}"
}
```
*(Use `"body_base64"` instead of `"body"` for binary request bodies.)*

### Hook: `rewrite_response`

**Request `params`:** `{ "method", "url", "host", "path", "status", "headers", "body_base64" }`

**Response `result`** (all fields optional; return `null` to leave unchanged):
```json
{
  "status": 200,
  "set_headers": { "X-Decoded-By": "custom-plugin" },
  "del_headers": [],
  "body": "{\"ok\":true}"
}
```

---

## Managing Plugins & Protobuf via CLI

```bash
# Plugin lifecycle
vela plugin list --json
vela plugin new my-decoder --lang python --install
vela plugin install ./my-plugin --link
vela plugin inspect ext.my-decoder --json
vela plugin test ext.my-decoder --method rewrite_response --json
vela plugin disable ext.my-decoder
vela plugin enable ext.my-decoder
vela plugin remove ext.my-decoder
vela plugin reload

# Protobuf / RPC Schema Registry
vela plugin protobuf status --json
vela plugin protobuf add-dir ~/work/my-service/proto
vela plugin protobuf add-mapping --id user-profile --url "*/api/v1/user/profile" --req user.v1.GetProfileRequest --res user.v1.GetProfileResponse
vela plugin protobuf apply ./protobuf.yaml
vela plugin protobuf decode --type user.v1.GetProfileResponse ./payload.bin --json
```
