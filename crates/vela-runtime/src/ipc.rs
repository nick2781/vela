//! Local private IPC control plane (`vela-ctl.sock`) powering the AI-friendly `vela` CLI.
use crate::RuntimeHandle;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::sync::watch;
use vela_domain::{
    AppCommand, BreakpointDecision, BreakpointRule, CaptureHeader, ComposeRequest, DnsRecordType,
    GrpcClientRequest, MockRule, OutboundMode, ResolverCache, ThrottleConfig, ThrottlePreset,
    VelaError, build_incident_bundle, diff_exchanges, export_har, export_session,
};

#[derive(Debug, Serialize, Deserialize)]
struct IpcRequest {
    op: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
struct IpcResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub fn control_socket_path() -> Result<PathBuf, VelaError> {
    if let Some(custom) = std::env::var_os("VELA_SOCKET")
        && !custom.is_empty()
    {
        return Ok(PathBuf::from(custom));
    }
    Ok(vela_config::data_directory()?.join("vela-ctl.sock"))
}

pub fn cli_install_status() -> Option<PathBuf> {
    let candidates = cli_candidates();
    candidates.into_iter().find(|path| path.exists())
}

pub fn install_cli_symlink() -> Result<PathBuf, VelaError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let exe = std::env::current_exe().map_err(|e| VelaError::Io(e.kind().to_string()))?;
        let target = resolve_cli_binary(&exe);
        for candidate in cli_candidates() {
            if let Some(parent) = candidate.parent() {
                if !parent.exists() && std::fs::create_dir_all(parent).is_err() {
                    continue;
                }
                let _ = std::fs::remove_file(&candidate);
                if symlink(&target, &candidate).is_ok() {
                    return Ok(candidate);
                }
            }
        }
        Err(VelaError::Unavailable(
            "Could not create CLI symlink in /usr/local/bin or ~/.local/bin".into(),
        ))
    }
    #[cfg(not(unix))]
    {
        Err(VelaError::Unavailable(
            "CLI symlink installer is currently supported on macOS and Unix.".into(),
        ))
    }
}

fn cli_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(target_os = "macos")]
    {
        out.push(PathBuf::from("/usr/local/bin/vela"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        out.push(PathBuf::from(home).join(".local/bin/vela"));
    }
    out
}

#[cfg(unix)]
fn resolve_cli_binary(exe: &Path) -> PathBuf {
    // Prefer the bundled lightweight zero-GPUI `vela-cli` inside Vela.app when available.
    if let Some(dir) = exe.parent() {
        let sibling_cli = dir.join("vela-cli");
        if sibling_cli.exists() {
            return sibling_cli;
        }
    }
    if exe.to_string_lossy().contains("Vela.app/Contents/MacOS") {
        let app_cli = PathBuf::from("/Applications/Vela.app/Contents/MacOS/vela-cli");
        if app_cli.exists() {
            return app_cli;
        }
        let app_bin = PathBuf::from("/Applications/Vela.app/Contents/MacOS/vela");
        if app_bin.exists() {
            return app_bin;
        }
    }
    exe.to_path_buf()
}

pub fn agent_skill_markdown() -> &'static str {
    r#"---
name: vela
description: Control Vela network proxy, inspect live HTTPS/SSE/WebSocket captures, compose & replay requests, diff responses, manage mocks/rules/DNS, and run network diagnostics using the `vela` CLI.
---

# Vela CLI & MCP Skill

Use Vela either as a **native stdio MCP server (`vela mcp`)** or via the **`vela` CLI (`--json`)** to inspect live HTTPS/gRPC/SSE/WebSocket traffic, apply temporary YAML Rewrite/Mock rules, decode Protobuf payloads, and control the running Vela desktop app over its private local socket (`vela-ctl.sock`).

## Native MCP Server (`vela mcp`)

Vela ships a zero-config JSON-RPC 2.0 stdio MCP server (`protocolVersion: "2024-11-05"`). Add it to Claude Code, Cursor, or Antigravity:

```json
{
  "mcpServers": {
    "vela": {
      "command": "vela",
      "args": ["mcp"]
    }
  }
}
```

Exposed MCP tools:
- `vela_status` — Runtime status, routing mode, ports, proxy/TUN/capture state
- `vela_capture_list` — List captured exchanges (`host`, `method`, `status`, `protocol`, `body_query`, `limit`)
- `vela_capture_inspect` — Full request/response headers, bodies, decoded Protobuf/plugin payloads, and WS/SSE frames by `id`
- `vela_capture_replay` — Replay a captured exchange by `id`
- `vela_rule_apply_ttl` — Validate and apply an ephemeral YAML Rewrite/Mock rule pack with `ttl` (default `15m`)
- `vela_rule_list` — List active YAML rule packs
- `vela_rule_clear_ephemeral` — Remove all ephemeral agent rule packs
- `vela_proto_decode` — Decode base64 Protobuf/gRPC payload using a configured message type
- `vela_route_check` — Run connectivity / egress probe (optional `url` or `proxy`)
- `vela_client_http` — Send an HTTP/HTTPS request through Vela (recorded in Capture)
- `vela_client_grpc` — Send a native HTTP/2 gRPC unary request using loaded `.proto` schemas

## Core CLI Commands

- **Headless Daemon & Health Diagnostics**:
  - `vela daemon --capture-port 9098 --mitm` (run Capture Proxy, IPC, YAML Rules & Plugins headlessly; add `--no-capture` for IPC-only, `--json` for machine-readable ready banner)
  - `vela doctor --json`
  - `vela status --json`

- **Built-in HTTP & gRPC Client (`vela call`)**:
  - `vela call http POST https://api.example.com/v1/test -H "Content-Type: application/json" -d '{"ok":true}' --json` (supports `-d @payload.json`)
  - `vela call grpc https://rpc.example.test user.v1.UserService/GetProfile -H "authorization: Bearer token" -d '{"userId":"u_1"}' --json`
  - `vela call grpc-methods --json` (list loaded `.proto` gRPC services, methods & sample JSON)

- **Capture & HTTPS / gRPC / Protobuf / SSE / WebSocket Debugging**:
  - Start / stop capture: `vela capture on --takeover --json` / `vela capture off`
  - Unified filter bar (`--query`, `--regex`, `--protocol`, `--rule`, `--body-query`, `--body-regex`) works on `list`, `watch`, and `wait`:
    - `vela capture list --query "host:rpc.example.test proto:grpc status:200" --json`
    - `vela capture list --body-query "checkout" --json`
    - `vela capture watch --protocol grpc --body-regex "vip|quota" --json`
    - `vela capture wait --query "method:POST path:/v1/checkout" --timeout 30 --json`
  - Export redacted incident bundle (headers/tokens masked + DNS + matched rule): `vela capture bundle <id> --json`
  - Interactive breakpoints: `vela capture breakpoint list|add|remove|pending|resume|abort`
  - Export/import HAR 1.2 or full `.vela` capture session archives (preserving frames, trailers & decoded bodies):
    - `vela capture export <file.har>` / `vela capture import <file.har> --json`
    - `vela capture export-session <session.vela> --json` / `vela capture import-session <session.vela> --json`
  - Inspect headers, body, decoded Protobuf/gRPC, cURL/Fetch/Python, raw HTTP, or before/after rewrite diff:
    - `vela capture show <id> --json`
    - `vela capture show <id> --format curl|fetch|python|raw|decoded`
    - `vela capture show <id> --diff`
  - Replay with CI assertions or compose modified requests:
    - `vela capture replay <id> --assert status=200 --assert max_ms=500 --assert json.ok=true --json`
    - `vela capture compose --method POST --url https://api.example.com/v1/test -H "Content-Type: application/json" --body '{"ok":true}' --json`
  - Diff two captured requests (headers + JSON body paths): `vela capture diff <id_a> <id_b> --json`
  - Manage Map Local mocks & MITM hosts:
    - `vela capture mock add "*/v1/flags*" --body '{"beta":true}' --status 200 --json`
    - `vela capture mitm add api.example.com --json`
  - iOS Simulator CA trust:
    - `vela capture simulator list --json`
    - `vela capture simulator install-ca --json`

- **Declarative YAML Rule Packs (Automated Request/Response Mock, Rewrite & JSON/Protobuf Patch)**:
  - List / inspect active rule packs: `vela rules list --json` / `vela rules show <name> --json`
  - Generate a starter YAML Rule Pack directly from a captured exchange: `vela rules from-capture <id>`
  - Validate or dry-run a YAML rule pack (pass `-` to read YAML from stdin):
    - `vela rules validate ./mock.yaml --json`
    - `vela rules test ./mock.yaml --method POST --url https://api.example.com/v2/orders --body '{"a":1}' --json`
  - Apply a rule pack (supports stdin `-` and human `--ttl` like `15m`, `1h`, `300s`):
    - `vela rules apply ./mock.yaml --ephemeral --ttl 15m --json`
    - `cat mock.yaml | vela rules apply - --ephemeral --ttl 15m --json`
  - Enable / disable / remove / clear ephemeral packs: `vela rules enable <name>` / `vela rules disable <name>` / `vela rules remove <name>` / `vela rules clear-ephemeral`

- **Plugins, Built-in Decoders, Toolbox & Protobuf / RPC Schemas**:
  - Built-in Rust plugins (always active, zero Python/Node runtime required):
    - `vela.capture` (Traffic Capture & MITM), `vela.routing` (Policy Routing Engine), `vela.diagnostics` (Network Diagnostics), `vela.rules.yaml` (Declarative YAML Rule Packs), `vela.decoder.protobuf` (Protobuf / RPC Decoder), `vela.decoder.sse` (general-purpose SSE Decoder + AI transcript), `vela.decoder.jwt` (JWT Inspector), `vela.decoder.graphql` (GraphQL Inspector), `vela.tools.codec` (Codec Toolbox sidebar workbench).
  - List / inspect / reload plugins: `vela plugin list --json` / `vela plugin inspect <id> --json` / `vela plugin reload --json`
  - Enable / disable custom external plugins (`ext.<name>`): `vela plugin enable <id>` / `vela plugin disable <id>`
  - Scaffold, install, test & remove external JSON-RPC plugins in **any language** (`python`, `node`, `go`, `rust`, `shell`):
    - `vela plugin new my-decoder --lang python --install --link --json`
    - `vela plugin new my-decoder --lang node|go|rust|shell --install --link --json`
    - `vela plugin install ./my-plugin --link --json`
    - `vela plugin test ext.my-decoder --method decode_payload --json`
    - `vela plugin remove ext.my-decoder --json`
  - Manage Protobuf / RPC `.proto` schemas & decode samples:
    - `vela plugin protobuf status --json`
    - `vela plugin protobuf add-dir /path/to/protos --json` / `remove-dir /path/to/protos`
    - `vela plugin protobuf add-mapping --id user-rpc --url "*/user.v1.UserService/GetProfile*" --req user.v1.GetProfileRequest --res user.v1.GetProfileResponse --json`
    - `vela plugin protobuf apply ./protobuf.yaml --json`
    - `vela plugin protobuf decode --type user.v1.GetProfileResponse ./payload.bin --json`

- **Routing, Policies, Rules, DNS & Connectivity**:
  - `vela route mode rule|global|direct --json`
  - `vela route proxy on|off --json` / `vela route tun on|off --json`
  - `vela route policy list --json` / `vela route policy select <group> <node>`
  - `vela route rule test example.com --json`
  - `vela route dns query example.com --json` / `vela route dns stream --json`
  - `vela route check --url https://api.github.com --json`

- **Live Traffic & History**:
  - `vela traffic watch --process curl --json`
  - `vela traffic requests --host github.com --json`
  - `vela traffic history --days 7 --json`
"#
}

pub fn install_agent_skill() -> Result<Vec<PathBuf>, VelaError> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| VelaError::Unavailable("HOME directory unavailable".into()))?;
    let roots = [
        home.join(".claude"),
        home.join(".codex"),
        home.join(".cursor"),
        home.join(".gemini/antigravity"),
    ];
    let mut targets: Vec<PathBuf> = roots
        .iter()
        .filter(|root| root.exists())
        .map(|root| root.join("skills/vela/SKILL.md"))
        .collect();
    if targets.is_empty() {
        targets.push(home.join(".claude/skills/vela/SKILL.md"));
    }
    let content = agent_skill_markdown();
    let mut installed = Vec::new();
    for path in targets {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| VelaError::Io(format!("{}: {}", parent.display(), e.kind())))?;
        }
        std::fs::write(&path, content)
            .map_err(|e| VelaError::Io(format!("{}: {}", path.display(), e.kind())))?;
        installed.push(path);
    }
    Ok(installed)
}

#[cfg(unix)]
pub(crate) fn spawn_server(
    handle: RuntimeHandle,
    socket_override: Option<PathBuf>,
    mut stop: watch::Receiver<bool>,
) {
    tokio::spawn(async move {
        let path = match socket_override {
            Some(path) => path,
            None => match control_socket_path() {
                Ok(path) => path,
                Err(_) => return,
            },
        };
        if let Err(err) = serve_at(path, handle, &mut stop).await {
            tracing::warn!(%err, "local IPC control server exited");
        }
    });
}

#[cfg(not(unix))]
pub(crate) fn spawn_server(
    _handle: RuntimeHandle,
    _socket_override: Option<PathBuf>,
    _stop: watch::Receiver<bool>,
) {
}

#[cfg(unix)]
async fn serve_at(
    path: PathBuf,
    handle: RuntimeHandle,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), VelaError> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixListener,
    };

    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).map_err(|e| VelaError::Io(e.kind().to_string()))?;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

    loop {
        tokio::select! {
            _ = stop.changed() => {
                if *stop.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else {
                    continue;
                };
                let handle = handle.clone();
                tokio::spawn(async move {
                    let (read_half, mut write_half) = stream.into_split();
                    let mut reader = BufReader::new(read_half);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let req = match serde_json::from_str::<IpcRequest>(line.trim()) {
                        Ok(req) => req,
                        Err(err) => {
                            let resp = IpcResponse {
                                ok: false,
                                data: None,
                                error: Some(format!("invalid request: {err}")),
                            };
                            if let Ok(mut encoded) = serde_json::to_string(&resp) {
                                encoded.push('\n');
                                let _ = write_half.write_all(encoded.as_bytes()).await;
                                let _ = write_half.flush().await;
                            }
                            return;
                        }
                    };
                    if req.op == "capture.watch" {
                        stream_capture_watch(&handle, &req.params, &mut write_half).await;
                        return;
                    }
                    if req.op == "traffic.watch" {
                        stream_traffic_watch(&handle, &req.params, &mut write_half).await;
                        return;
                    }
                    let resp = match dispatch(&handle, &req.op, &req.params).await {
                        Ok(data) => IpcResponse {
                            ok: true,
                            data: Some(data),
                            error: None,
                        },
                        Err(err) => IpcResponse {
                            ok: false,
                            data: None,
                            error: Some(err.to_string()),
                        },
                    };
                    if let Ok(mut encoded) = serde_json::to_string(&resp) {
                        encoded.push('\n');
                        let _ = write_half.write_all(encoded.as_bytes()).await;
                        let _ = write_half.flush().await;
                    }
                });
            }
        }
    }
    let _ = std::fs::remove_file(&path);
    Ok(())
}

#[cfg(unix)]
pub async fn send_ipc_request(op: &str, params: Value) -> Result<Value, VelaError> {
    let path = control_socket_path()?;
    send_ipc_request_to(&path, op, params).await
}

#[cfg(unix)]
pub async fn send_ipc_request_to(path: &Path, op: &str, params: Value) -> Result<Value, VelaError> {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };

    let stream = UnixStream::connect(path).await.map_err(|_| {
        VelaError::Unavailable(format!(
            "Vela is not running (control socket not reachable at {}). Launch Vela first.",
            path.display()
        ))
    })?;
    let (read_half, mut write_half) = stream.into_split();
    let req = IpcRequest {
        op: op.to_owned(),
        params,
    };
    let mut encoded = serde_json::to_string(&req).map_err(|_| VelaError::Response)?;
    encoded.push('\n');
    write_half
        .write_all(encoded.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    write_half.flush().await.map_err(|_| VelaError::Transport)?;

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .await
        .map_err(|_| VelaError::Transport)?;
    if n == 0 {
        return Err(VelaError::Transport);
    }
    let resp: IpcResponse = serde_json::from_str(line.trim()).map_err(|_| VelaError::Response)?;
    if resp.ok {
        Ok(resp.data.unwrap_or(Value::Null))
    } else {
        Err(VelaError::Unavailable(
            resp.error.unwrap_or_else(|| "IPC request failed".into()),
        ))
    }
}

#[cfg(unix)]
pub async fn send_ipc_stream<F>(op: &str, params: Value, mut on_event: F) -> Result<(), VelaError>
where
    F: FnMut(Value) -> bool,
{
    let path = control_socket_path()?;
    send_ipc_stream_to(&path, op, params, &mut on_event).await
}

#[cfg(unix)]
pub async fn send_ipc_stream_to<F>(
    path: &Path,
    op: &str,
    params: Value,
    on_event: &mut F,
) -> Result<(), VelaError>
where
    F: FnMut(Value) -> bool,
{
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::UnixStream,
    };

    let stream = UnixStream::connect(path).await.map_err(|_| {
        VelaError::Unavailable(format!(
            "Vela is not running (control socket not reachable at {}). Launch Vela first.",
            path.display()
        ))
    })?;
    let (read_half, mut write_half) = stream.into_split();
    let req = IpcRequest {
        op: op.to_owned(),
        params,
    };
    let mut encoded = serde_json::to_string(&req).map_err(|_| VelaError::Response)?;
    encoded.push('\n');
    write_half
        .write_all(encoded.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    write_half.flush().await.map_err(|_| VelaError::Transport)?;

    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|_| VelaError::Transport)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp: IpcResponse = serde_json::from_str(trimmed).map_err(|_| VelaError::Response)?;
        if !resp.ok {
            return Err(VelaError::Unavailable(
                resp.error.unwrap_or_else(|| "IPC stream failed".into()),
            ));
        }
        if let Some(data) = resp.data
            && !on_event(data)
        {
            break;
        }
    }
    Ok(())
}

#[cfg(not(unix))]
pub async fn send_ipc_stream<F>(_op: &str, _params: Value, _on_event: F) -> Result<(), VelaError>
where
    F: FnMut(Value) -> bool,
{
    Err(VelaError::Unavailable(
        "Local IPC control plane is currently supported on Unix/macOS.".into(),
    ))
}

#[cfg(unix)]
async fn stream_capture_watch<W>(handle: &RuntimeHandle, params: &Value, write_half: &mut W)
where
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::AsyncWriteExt;
    let filter = match CaptureFilterSpec::from_params(params) {
        Ok(f) => f,
        Err(err) => {
            let resp = IpcResponse {
                ok: false,
                data: None,
                error: Some(err.to_string()),
            };
            if let Ok(mut line) = serde_json::to_string(&resp) {
                line.push('\n');
                let _ = write_half.write_all(line.as_bytes()).await;
                let _ = write_half.flush().await;
            }
            return;
        }
    };
    let max_count = params.get("count").and_then(Value::as_u64);
    let include_existing = params
        .get("existing")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut rx = handle.capture.clone();
    let mut last_seen_id = if include_existing {
        0
    } else {
        rx.borrow()
            .exchanges
            .iter()
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
    };
    let mut emitted = 0u64;

    loop {
        let batch: Vec<Value> = {
            let snap = rx.borrow();
            let mut fresh: Vec<_> = snap
                .exchanges
                .iter()
                .filter(|ex| ex.id > last_seen_id)
                .filter(|ex| filter.matches(ex))
                .cloned()
                .collect();
            fresh.sort_by_key(|e| e.id);
            if let Some(max_id) = snap.exchanges.iter().map(|e| e.id).max() {
                last_seen_id = last_seen_id.max(max_id);
            }
            fresh
                .into_iter()
                .map(|ex| capture_summary_json(&ex))
                .collect()
        };

        for item in batch {
            let resp = IpcResponse {
                ok: true,
                data: Some(item),
                error: None,
            };
            let Ok(mut line) = serde_json::to_string(&resp) else {
                continue;
            };
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err()
                || write_half.flush().await.is_err()
            {
                return;
            }
            emitted += 1;
            if max_count.is_some_and(|limit| emitted >= limit) {
                return;
            }
        }

        if rx.changed().await.is_err() {
            return;
        }
    }
}

#[cfg(unix)]
async fn stream_traffic_watch<W>(handle: &RuntimeHandle, params: &Value, write_half: &mut W)
where
    W: tokio::io::AsyncWrite + Unpin,
{
    use std::collections::HashSet;
    use tokio::io::AsyncWriteExt;

    let host_f = params
        .get("host")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let proc_f = params
        .get("process")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let policy_f = params
        .get("policy")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let max_count = params.get("count").and_then(Value::as_u64);
    let include_existing = params
        .get("existing")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut rx = handle.connections.clone();
    let mut seen: HashSet<String> = if include_existing {
        HashSet::new()
    } else {
        rx.borrow().active.iter().map(|c| c.id.clone()).collect()
    };
    let mut emitted = 0u64;

    loop {
        let batch: Vec<Value> = {
            let snap = rx.borrow();
            let mut out = Vec::new();
            for c in &snap.active {
                if !seen.insert(c.id.clone()) {
                    continue;
                }
                let policy = c.chains.last().map(String::as_str).unwrap_or_default();
                let ok = host_f
                    .as_deref()
                    .is_none_or(|h| c.host.to_ascii_lowercase().contains(h))
                    && proc_f
                        .as_deref()
                        .is_none_or(|p| c.process.to_ascii_lowercase().contains(p))
                    && policy_f
                        .as_deref()
                        .is_none_or(|pol| policy.to_ascii_lowercase().contains(pol));
                if ok {
                    out.push(json!({
                        "id": c.id,
                        "host": c.host,
                        "port": c.port,
                        "process": c.process,
                        "device": c.device_label(),
                        "protocol": c.protocol().label(),
                        "rule": c.rule,
                        "policy": policy,
                        "upload": c.upload,
                        "download": c.download,
                    }));
                }
            }
            if seen.len() > 4000 {
                seen = snap.active.iter().map(|c| c.id.clone()).collect();
            }
            out
        };

        for item in batch {
            let resp = IpcResponse {
                ok: true,
                data: Some(item),
                error: None,
            };
            let Ok(mut line) = serde_json::to_string(&resp) else {
                continue;
            };
            line.push('\n');
            if write_half.write_all(line.as_bytes()).await.is_err()
                || write_half.flush().await.is_err()
            {
                return;
            }
            emitted += 1;
            if max_count.is_some_and(|limit| emitted >= limit) {
                return;
            }
        }

        if rx.changed().await.is_err() {
            return;
        }
    }
}

fn matches_status_filter(status: Option<u16>, filter: &str) -> bool {
    let Some(code) = status else {
        return false;
    };
    if let Some(prefix) = filter.strip_suffix("xx")
        && let Ok(digit) = prefix.parse::<u16>()
    {
        return code / 100 == digit;
    }
    filter.parse::<u16>().is_ok_and(|exact| code == exact)
}

enum BodyQueryMatcher {
    Substring(String),
    Regex(regex::Regex),
}

impl BodyQueryMatcher {
    fn parse(raw: &str, regex_mode: bool) -> Result<Self, VelaError> {
        let trimmed = raw.trim();
        let regex_literal =
            if trimmed.len() >= 3 && trimmed.starts_with('/') && trimmed.ends_with("/i") {
                Some(&trimmed[1..trimmed.len() - 2])
            } else if trimmed.len() >= 2 && trimmed.starts_with('/') && trimmed.ends_with('/') {
                Some(&trimmed[1..trimmed.len() - 1])
            } else {
                None
            };
        if let Some(inner) = regex_literal {
            let re = regex::RegexBuilder::new(inner)
                .case_insensitive(true)
                .build()
                .map_err(|e| VelaError::Configuration(format!("invalid body_query regex: {e}")))?;
            return Ok(Self::Regex(re));
        }
        if regex_mode {
            let re = regex::RegexBuilder::new(trimmed)
                .case_insensitive(true)
                .build()
                .map_err(|e| VelaError::Configuration(format!("invalid body_query regex: {e}")))?;
            return Ok(Self::Regex(re));
        }
        Ok(Self::Substring(trimmed.to_lowercase()))
    }

    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Substring(needle) => text.to_lowercase().contains(needle),
            Self::Regex(re) => re.is_match(text),
        }
    }
}

struct CaptureFilterSpec {
    host: Option<String>,
    path: Option<String>,
    method: Option<String>,
    status: Option<String>,
    action: Option<String>,
    client_ip: Option<String>,
    process: Option<String>,
    stream_only: bool,
    query: Option<String>,
    regex_mode: bool,
    protocol: Option<String>,
    rule: Option<String>,
    body_regex: Option<regex::Regex>,
    body_query: Option<BodyQueryMatcher>,
}

impl CaptureFilterSpec {
    fn from_params(params: &Value) -> Result<Self, VelaError> {
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let regex_mode = params
            .get("regex")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(q) = query.as_deref() {
            // Validate unified filter syntax up front so errors surface immediately.
            let dummy = vela_domain::CapturedExchange::default();
            let _ = crate::matches_capture_filter(&dummy, q, regex_mode)?;
        }
        let body_regex = match params
            .get("body_regex")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(pattern) => Some(
                regex::Regex::new(pattern)
                    .map_err(|e| VelaError::Configuration(format!("invalid body_regex: {e}")))?,
            ),
            None => None,
        };
        let body_query = match params
            .get("body_query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => Some(BodyQueryMatcher::parse(raw, regex_mode)?),
            None => None,
        };
        Ok(Self {
            host: params
                .get("host")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase),
            path: params
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase),
            method: params
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_ascii_uppercase),
            status: params.get("status").and_then(|v| {
                v.as_str()
                    .map(str::to_ascii_lowercase)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            }),
            action: params
                .get("action")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase),
            client_ip: params
                .get("client_ip")
                .and_then(Value::as_str)
                .map(str::to_owned),
            process: params
                .get("process")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase),
            stream_only: params
                .get("stream")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            query,
            regex_mode,
            protocol: params
                .get("protocol")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase),
            rule: params
                .get("rule")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase),
            body_regex,
            body_query,
        })
    }

    fn matches(&self, ex: &vela_domain::CapturedExchange) -> bool {
        let base_ok = self.host.as_deref().is_none_or(|h| {
            ex.host.to_ascii_lowercase().contains(h) || ex.url.to_ascii_lowercase().contains(h)
        }) && self
            .path
            .as_deref()
            .is_none_or(|p| ex.path.to_ascii_lowercase().contains(p))
            && self
                .method
                .as_deref()
                .is_none_or(|m| ex.method.eq_ignore_ascii_case(m))
            && self
                .status
                .as_deref()
                .is_none_or(|s| matches_status_filter(ex.status, s))
            && self
                .action
                .as_deref()
                .is_none_or(|a| ex.action.label().eq_ignore_ascii_case(a))
            && self
                .client_ip
                .as_deref()
                .is_none_or(|ip| ex.client_ip == ip)
            && self
                .process
                .as_deref()
                .is_none_or(|p| ex.source_label().to_ascii_lowercase().contains(p))
            && (!self.stream_only || ex.is_stream());
        if !base_ok {
            return false;
        }
        if let Some(proto) = self.protocol.as_deref() {
            let matched_proto = match proto {
                "sse" => ex.stream_kind == vela_domain::StreamKind::Sse,
                "ws" | "websocket" => ex.stream_kind == vela_domain::StreamKind::WebSocket,
                "graphql" | "gql" => ex.graphql_operation().is_some(),
                "grpc" => ex
                    .protocol_tag
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("grpc")),
                "proto" | "protobuf" => ex.protocol_tag.as_deref().is_some_and(|t| {
                    t.eq_ignore_ascii_case("protobuf") || t.eq_ignore_ascii_case("grpc")
                }),
                other => ex
                    .protocol_tag
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(other)),
            };
            if !matched_proto {
                return false;
            }
        }
        if let Some(rule) = self.rule.as_deref() {
            let hit = ex.matched_rules.iter().any(|h| {
                h.pack.to_ascii_lowercase().contains(rule)
                    || h.rule_id.to_ascii_lowercase().contains(rule)
            });
            if !hit {
                return false;
            }
        }
        if let Some(re) = &self.body_regex {
            let hit = re.is_match(&ex.request_body)
                || re.is_match(&ex.response_body)
                || ex
                    .decoded_request_body
                    .as_deref()
                    .is_some_and(|b| re.is_match(b))
                || ex
                    .decoded_response_body
                    .as_deref()
                    .is_some_and(|b| re.is_match(b));
            if !hit {
                return false;
            }
        }
        if let Some(bq) = &self.body_query {
            let hit = bq.matches(&ex.request_body)
                || bq.matches(&ex.response_body)
                || ex
                    .decoded_request_body
                    .as_deref()
                    .is_some_and(|b| bq.matches(b))
                || ex
                    .decoded_response_body
                    .as_deref()
                    .is_some_and(|b| bq.matches(b));
            if !hit {
                return false;
            }
        }
        if let Some(q) = self.query.as_deref()
            && !crate::matches_capture_filter(ex, q, self.regex_mode).unwrap_or(false)
        {
            return false;
        }
        true
    }
}

fn format_raw_http_exchange(ex: &vela_domain::CapturedExchange) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "{} {} HTTP/1.1\nHost: {}\n",
        ex.method,
        if ex.path.is_empty() { "/" } else { &ex.path },
        ex.host
    ));
    for h in &ex.request_headers {
        if !h.name.eq_ignore_ascii_case("host") {
            out.push_str(&format!("{}: {}\n", h.name, h.value));
        }
    }
    out.push('\n');
    if !ex.request_body.is_empty() {
        out.push_str(&ex.request_body);
        out.push('\n');
    }
    out.push_str(&format!(
        "\n--- HTTP/1.1 {} ---\n",
        ex.status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "PENDING".into())
    ));
    for h in &ex.response_headers {
        out.push_str(&format!("{}: {}\n", h.name, h.value));
    }
    out.push('\n');
    if !ex.response_body.is_empty() {
        out.push_str(&ex.response_body);
        out.push('\n');
    }
    out
}

fn capture_summary_json(ex: &vela_domain::CapturedExchange) -> Value {
    json!({
        "id": ex.id,
        "time": ex.local_time,
        "client_ip": ex.client_ip,
        "client_process": ex.client_process,
        "source": ex.source_label(),
        "method": ex.method,
        "status": ex.status,
        "host": ex.host,
        "path": ex.path,
        "url": ex.url,
        "elapsed_ms": ex.elapsed_ms,
        "action": ex.action.label(),
        "protocol_tag": ex.protocol_tag,
        "decoded_response_type": ex.decoded_response_type,
        "matched_rules_count": ex.matched_rules.len(),
        "has_rewrite_diff": ex.original_request_body.is_some() || ex.original_response_body.is_some(),
        "graphql_operation": ex.graphql_operation(),
        "stream_kind": ex.stream_kind,
        "frames_count": ex.frames.len(),
        "request_bytes": ex.request_bytes,
        "response_bytes": ex.response_bytes,
        "note": ex.note,
    })
}

#[cfg(not(unix))]
pub async fn send_ipc_request(_op: &str, _params: Value) -> Result<Value, VelaError> {
    Err(VelaError::Unavailable(
        "Local IPC control plane is currently supported on Unix/macOS.".into(),
    ))
}

async fn dispatch(handle: &RuntimeHandle, op: &str, params: &Value) -> Result<Value, VelaError> {
    match op {
        "status" => {
            let settings = handle.settings.borrow().clone();
            let telemetry = handle.telemetry.borrow().clone();
            let capture = handle.capture.borrow().clone();
            let profiles = handle.profiles.borrow().clone();
            let active_profile = profiles
                .profiles
                .iter()
                .find(|p| profiles.selected.as_deref() == Some(p.id.as_str()))
                .map(|p| p.name.clone());
            Ok(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "connected": settings.connected,
                "mock": settings.mock,
                "mode": format!("{:?}", settings.mode).to_lowercase(),
                "system_proxy": settings.system_proxy,
                "tun": settings.tun,
                "mixed_port": settings.mixed_port,
                "active_profile": active_profile,
                "active_connections": telemetry.active_connections,
                "upload_bps": telemetry.traffic.upload,
                "download_bps": telemetry.traffic.download,
                "capture": {
                    "running": capture.running,
                    "mitm_enabled": capture.config.mitm_enabled,
                    "takeover_system_proxy": capture.config.takeover_system_proxy,
                    "listen_addr": capture.listen_addr,
                    "lan_addr": capture.lan_addr,
                    "ca_url": capture.ca_url,
                    "total_captured": capture.total_captured,
                    "buffered": capture.exchanges.len(),
                }
            }))
        }
        "mode" => {
            let raw = params
                .get("mode")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing mode".into()))?;
            let mode = match raw.to_ascii_lowercase().as_str() {
                "rule" => OutboundMode::Rule,
                "global" => OutboundMode::Global,
                "direct" => OutboundMode::Direct,
                _ => {
                    return Err(VelaError::Configuration(
                        "mode must be rule, global, or direct".into(),
                    ));
                }
            };
            handle.send(AppCommand::SetMode(mode))?;
            Ok(json!({ "mode": raw.to_ascii_lowercase() }))
        }
        "proxy" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| VelaError::Configuration("missing enabled boolean".into()))?;
            handle.send(AppCommand::SetSystemProxy(enabled))?;
            Ok(json!({ "system_proxy": enabled }))
        }
        "tun" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| VelaError::Configuration("missing enabled boolean".into()))?;
            handle.send(AppCommand::SetTun(enabled))?;
            Ok(json!({ "tun": enabled }))
        }
        "capture.toggle" => {
            let mut cfg = handle.capture.borrow().config.clone();
            if let Some(enabled) = params.get("enabled").and_then(Value::as_bool) {
                cfg.enabled = enabled;
            }
            if let Some(mitm) = params.get("mitm").and_then(Value::as_bool) {
                cfg.mitm_enabled = mitm;
            }
            if let Some(takeover) = params.get("takeover").and_then(Value::as_bool) {
                cfg.takeover_system_proxy = takeover;
            }
            if let Some(port) = params.get("port").and_then(Value::as_u64)
                && (1024..=65535).contains(&port)
            {
                cfg.listen_port = port as u16;
            }
            handle.update_capture_config(cfg.clone()).await?;
            let snap = handle.capture.borrow().clone();
            Ok(json!({
                "running": snap.running,
                "listen_addr": snap.listen_addr,
                "lan_addr": snap.lan_addr,
                "ca_url": snap.ca_url,
                "mitm_enabled": cfg.mitm_enabled,
                "takeover_system_proxy": cfg.takeover_system_proxy,
            }))
        }
        "capture.list" => {
            let snap = handle.capture.borrow().clone();
            let filter = CaptureFilterSpec::from_params(params)?;
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 500) as usize;

            let items: Vec<Value> = snap
                .exchanges
                .iter()
                .filter(|ex| filter.matches(ex))
                .take(limit)
                .map(capture_summary_json)
                .collect();
            Ok(json!({
                "total": snap.exchanges.len(),
                "count": items.len(),
                "items": items,
            }))
        }
        "capture.show" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing capture id".into()))?;
            let snap = handle.capture.borrow().clone();
            let ex = snap
                .exchanges
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{id} not found")))?;
            Ok(json!({
                "exchange": ex,
                "pretty_request_body": ex.formatted_request_body(),
                "pretty_response_body": ex.formatted_response_body(),
                "raw_http": format_raw_http_exchange(ex),
                "has_rewrite_diff": ex.original_request_body.is_some() || ex.original_response_body.is_some(),
                "curl": ex.to_curl(),
                "fetch": ex.to_fetch(),
                "python": ex.to_python_requests(),
            }))
        }
        "capture.replay" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing capture id".into()))?;
            let snap = handle.capture.borrow().clone();
            let ex = snap
                .exchanges
                .iter()
                .find(|e| e.id == id)
                .cloned()
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{id} not found")))?;
            let replayed = handle.replay_capture(ex).await?;
            Ok(json!({
                "replayed_from": id,
                "exchange": replayed,
            }))
        }
        "capture.compose" | "client.http" => {
            let method = params
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET")
                .to_owned();
            let url = params
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing url".into()))?
                .to_owned();
            let body = params
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let headers = parse_capture_headers(params.get("headers"));
            let composed = handle
                .compose_capture(ComposeRequest {
                    method,
                    url,
                    headers,
                    body,
                })
                .await?;
            Ok(json!({ "exchange": composed }))
        }
        "client.grpc" => {
            let endpoint = params
                .get("endpoint")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing gRPC endpoint".into()))?
                .to_owned();
            let (service, method) = if let (Some(svc), Some(meth)) = (
                params
                    .get("service")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
                params
                    .get("method")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            ) {
                (svc.to_owned(), meth.to_owned())
            } else if let Some(combined) = params
                .get("service_method")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let trimmed = combined.trim_start_matches('/');
                let (svc, meth) = trimmed.split_once('/').ok_or_else(|| {
                    VelaError::Configuration(format!(
                        "invalid service_method `{combined}` (expected `package.Service/Method`)"
                    ))
                })?;
                (svc.trim().to_owned(), meth.trim().to_owned())
            } else {
                return Err(VelaError::Configuration(
                    "missing gRPC service and method".into(),
                ));
            };
            let headers = parse_capture_headers(params.get("headers"));
            let body_json = params
                .get("body_json")
                .or_else(|| params.get("body"))
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_owned();
            let timeout_ms = params.get("timeout_ms").and_then(Value::as_u64);
            let exchange = handle
                .invoke_grpc_client(GrpcClientRequest {
                    endpoint,
                    service,
                    method,
                    headers,
                    body_json,
                    timeout_ms,
                })
                .await?;
            Ok(json!({ "exchange": exchange }))
        }
        "proto.methods" => {
            let methods = handle.list_grpc_methods().await?;
            Ok(json!({
                "count": methods.len(),
                "methods": methods,
            }))
        }
        "capture.diff" => {
            let left_id = params
                .get("left_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing left_id".into()))?;
            let right_id = params
                .get("right_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing right_id".into()))?;
            let snap = handle.capture.borrow().clone();
            let left = snap
                .exchanges
                .iter()
                .find(|e| e.id == left_id)
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{left_id} not found")))?;
            let right = snap
                .exchanges
                .iter()
                .find(|e| e.id == right_id)
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{right_id} not found")))?;
            let diff = diff_exchanges(left, right);
            Ok(json!({
                "total_changes": diff.total_changes(),
                "diff": diff,
            }))
        }
        "capture.simulator.list" => {
            let devices = handle.list_booted_simulators().await;
            Ok(json!({ "count": devices.len(), "devices": devices }))
        }
        "capture.simulator.install_ca" => {
            let udid = params
                .get("udid")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let message = handle.install_simulator_ca(udid).await?;
            Ok(json!({ "installed": true, "message": message }))
        }
        "doctor" => {
            let settings = handle.settings.borrow().clone();
            let capture = handle.capture.borrow().clone();
            let ca_path = vela_config::data_directory()
                .map(|d| d.join("ca").join("vela-root-ca.pem"))
                .ok();
            let ca_exists = ca_path.as_ref().is_some_and(|p| p.exists());
            let ca_trusted = match &ca_path {
                Some(p) if ca_exists => crate::capture::is_mac_root_ca_trusted(p).await,
                _ => false,
            };
            let simulators = handle.list_booted_simulators().await;
            let cli_path = cli_install_status();
            let checks = vec![
                json!({
                    "name": "desktop_ipc",
                    "status": "ok",
                    "detail": format!("Connected to Vela v{}", env!("CARGO_PKG_VERSION")),
                    "hint": Value::Null,
                }),
                json!({
                    "name": "routing_engine",
                    "status": if settings.connected { "ok" } else { "fail" },
                    "detail": if settings.connected {
                        format!("Running ({:?}, mixed port {})", settings.mode, settings.mixed_port)
                    } else {
                        "Routing engine disconnected".into()
                    },
                    "hint": if settings.connected { Value::Null } else { json!("Start the routing engine in Vela → Profiles or Settings.") },
                }),
                json!({
                    "name": "system_takeover",
                    "status": if settings.system_proxy || settings.tun { "ok" } else { "warn" },
                    "detail": format!("System Proxy: {}, TUN: {}", if settings.system_proxy { "on" } else { "off" }, if settings.tun { "on" } else { "off" }),
                    "hint": if settings.system_proxy || settings.tun { Value::Null } else { json!("Run `vela route proxy on` or `vela route tun on` to route traffic.") },
                }),
                json!({
                    "name": "capture_proxy",
                    "status": if capture.running { "ok" } else { "warn" },
                    "detail": if capture.running {
                        format!("Listening on {} (MITM: {}, buffered: {})", capture.listen_addr, if capture.config.mitm_enabled { "on" } else { "off" }, capture.exchanges.len())
                    } else {
                        "Capture proxy is off".into()
                    },
                    "hint": if capture.running { Value::Null } else { json!("Run `vela capture on --takeover` to start capturing HTTPS traffic.") },
                }),
                json!({
                    "name": "macos_root_ca",
                    "status": if ca_trusted { "ok" } else { "warn" },
                    "detail": if ca_trusted {
                        "Vela Root CA is installed and trusted in macOS Keychain"
                    } else if ca_exists {
                        "Vela Root CA generated but not trusted in macOS Keychain"
                    } else {
                        "Vela Root CA not generated yet"
                    },
                    "hint": if ca_trusted { Value::Null } else { json!("Click 'Install & Trust on This Mac' in Vela → Capture & MITM → Mobile CA.") },
                }),
                json!({
                    "name": "ios_simulator",
                    "status": "ok",
                    "detail": if simulators.is_empty() {
                        "No booted iOS Simulator detected".into()
                    } else {
                        format!("{} booted: {}", simulators.len(), simulators.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "))
                    },
                    "hint": if simulators.is_empty() { Value::Null } else { json!("Run `vela capture simulator install-ca` to trust Vela CA inside booted simulators.") },
                }),
                json!({
                    "name": "cli_path",
                    "status": if cli_path.is_some() { "ok" } else { "warn" },
                    "detail": cli_path.as_ref().map_or_else(|| "Not linked in /usr/local/bin or ~/.local/bin".into(), |p| p.display().to_string()),
                    "hint": if cli_path.is_some() { Value::Null } else { json!("Install from Vela → Settings → Command-Line Tool.") },
                }),
            ];
            Ok(json!({
                "healthy": settings.connected,
                "checks": checks,
            }))
        }
        "capture.clear" => {
            handle.clear_captures();
            Ok(json!({ "cleared": true }))
        }
        "capture.export_har" => {
            let snap = handle.capture.borrow().clone();
            if let Some(path) = params.get("path").and_then(Value::as_str) {
                let target = PathBuf::from(path);
                handle
                    .export_har(target.clone(), snap.exchanges.clone())
                    .await?;
                Ok(json!({ "path": target, "entries": snap.exchanges.len() }))
            } else {
                let har = export_har(&snap.exchanges);
                let parsed: Value = serde_json::from_str(&har).unwrap_or(json!({}));
                Ok(parsed)
            }
        }
        "capture.bundle" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing capture id".into()))?;
            let snap = handle.capture.borrow().clone();
            let ex = snap
                .exchanges
                .iter()
                .find(|e| e.id == id)
                .cloned()
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{id} not found")))?;
            let settings = handle.settings.borrow().clone();
            let mode_str = format!("{:?}", settings.mode).to_lowercase();
            let matched_rule = handle
                .preview_rule(ex.host.clone())
                .await
                .ok()
                .and_then(|p| p.matched)
                .map(|m| format!("{},{} -> {}", m.kind, m.payload, m.policy));
            let dns_snap = handle.dns_stream.borrow().clone();
            let dns_answers: Vec<String> = dns_snap
                .events
                .iter()
                .filter(|ev| ev.domain.eq_ignore_ascii_case(&ex.host))
                .take(4)
                .map(|ev| ev.answer.clone())
                .filter(|a| !a.is_empty())
                .collect();
            let (_, bundle_json) =
                build_incident_bundle(&ex, matched_rule.as_deref(), &dns_answers, &mode_str);
            Ok(bundle_json)
        }
        "capture.wait" => {
            let filter = CaptureFilterSpec::from_params(params)?;
            let timeout_secs = params
                .get("timeout")
                .and_then(Value::as_u64)
                .unwrap_or(30)
                .clamp(1, 300);
            let mut rx = handle.capture.clone();
            let mut last_seen_id = rx
                .borrow()
                .exchanges
                .iter()
                .map(|e| e.id)
                .max()
                .unwrap_or(0);
            let deadline =
                tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
            loop {
                let matched = {
                    let snap = rx.borrow();
                    let found = snap
                        .exchanges
                        .iter()
                        .filter(|ex| ex.id > last_seen_id)
                        .find(|ex| filter.matches(ex))
                        .cloned();
                    if let Some(max_id) = snap.exchanges.iter().map(|e| e.id).max() {
                        last_seen_id = last_seen_id.max(max_id);
                    }
                    found
                };
                if let Some(ex) = matched {
                    return Ok(json!({
                        "exchange": ex,
                        "pretty_request_body": ex.formatted_request_body(),
                        "pretty_response_body": ex.formatted_response_body(),
                        "raw_http": format_raw_http_exchange(&ex),
                        "curl": ex.to_curl(),
                    }));
                }
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Err(VelaError::Unavailable(format!(
                        "Timed out after {timeout_secs}s waiting for a matching capture"
                    )));
                }
                if tokio::time::timeout(remaining, rx.changed()).await.is_err() {
                    return Err(VelaError::Unavailable(format!(
                        "Timed out after {timeout_secs}s waiting for a matching capture"
                    )));
                }
            }
        }
        "capture.import_har" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing HAR file path".into()))?;
            let count = handle.import_har_file(PathBuf::from(path)).await?;
            Ok(json!({ "imported": count, "path": path }))
        }
        "capture.export_session" => {
            let snap = handle.capture.borrow().clone();
            if let Some(path) = params
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let target = PathBuf::from(path);
                handle
                    .export_session(target.clone(), snap.exchanges.clone())
                    .await?;
                Ok(json!({ "path": target, "entries": snap.exchanges.len() }))
            } else {
                let raw = export_session(&snap.exchanges);
                let parsed: Value = serde_json::from_str(&raw).unwrap_or(json!({}));
                Ok(parsed)
            }
        }
        "capture.import_session" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing .vela session path".into()))?;
            let count = handle.import_session(PathBuf::from(path)).await?;
            Ok(json!({ "imported": count, "path": path }))
        }
        "capture.breakpoint.list" => {
            let snap = handle.capture.borrow().clone();
            Ok(json!({
                "rules": snap.config.breakpoints,
                "pending": snap.pending_breakpoints,
            }))
        }
        "capture.breakpoint.add" => {
            let pattern = params
                .get("pattern")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing url pattern".into()))?;
            let method = params
                .get("method")
                .and_then(Value::as_str)
                .map(|m| m.trim().to_ascii_uppercase())
                .filter(|m| !m.is_empty());
            let break_request = params
                .get("request")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let break_response = params
                .get("response")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut cfg = handle.capture.borrow().config.clone();
            let rule = BreakpointRule {
                id: format!("bp-{}", cfg.breakpoints.len() + 1),
                enabled: true,
                url_pattern: pattern.to_owned(),
                method,
                break_request,
                break_response,
            };
            cfg.breakpoints.push(rule.clone());
            handle.update_capture_config(cfg).await?;
            Ok(json!({ "added": rule }))
        }
        "capture.breakpoint.remove" => {
            let target = params
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    VelaError::Configuration("missing breakpoint id or pattern".into())
                })?;
            let mut cfg = handle.capture.borrow().config.clone();
            let before = cfg.breakpoints.len();
            cfg.breakpoints
                .retain(|r| r.id != target && r.url_pattern != target);
            let removed = before.saturating_sub(cfg.breakpoints.len());
            handle.update_capture_config(cfg).await?;
            Ok(json!({ "removed": removed }))
        }
        "capture.breakpoint.pending" => {
            let snap = handle.capture.borrow().clone();
            Ok(json!({
                "count": snap.pending_breakpoints.len(),
                "pending": snap.pending_breakpoints,
            }))
        }
        "capture.breakpoint.resume" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing breakpoint id".into()))?;
            let snap = handle.capture.borrow().clone();
            let bp = snap
                .pending_breakpoints
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .ok_or_else(|| VelaError::Unavailable(format!("breakpoint #{id} not pending")))?;
            let method = params
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(Some(bp.method));
            let url = params
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(Some(bp.url));
            let status = params
                .get("status")
                .and_then(Value::as_u64)
                .map(|s| s as u16)
                .or(bp.status);
            let body = params
                .get("body")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(bp.body);
            handle
                .resolve_breakpoint(
                    id,
                    BreakpointDecision::Continue {
                        method,
                        url,
                        status,
                        headers: bp.headers,
                        body,
                    },
                )
                .await?;
            Ok(json!({ "resumed": id }))
        }
        "capture.breakpoint.abort" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing breakpoint id".into()))?;
            handle
                .resolve_breakpoint(id, BreakpointDecision::Abort)
                .await?;
            Ok(json!({ "aborted": id }))
        }
        "capture.mock.list" => {
            let cfg = handle.capture.borrow().config.clone();
            Ok(json!({ "rules": cfg.mock_rules }))
        }
        "capture.mock.add" => {
            let pattern = params
                .get("pattern")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing url pattern".into()))?;
            let body = params
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or(r#"{"ok":true}"#)
                .to_owned();
            let status_code = params.get("status").and_then(Value::as_u64).unwrap_or(200) as u16;
            let content_type = params
                .get("content_type")
                .and_then(Value::as_str)
                .unwrap_or("application/json")
                .to_owned();
            let group = params
                .get("group")
                .and_then(Value::as_str)
                .unwrap_or("Default")
                .to_owned();
            let mut cfg = handle.capture.borrow().config.clone();
            let rule = MockRule {
                id: format!("mock-{}", cfg.mock_rules.len() + 1),
                enabled: true,
                group,
                url_pattern: pattern.to_owned(),
                status_code,
                content_type,
                body,
            };
            cfg.mock_rules.push(rule.clone());
            handle.update_capture_config(cfg).await?;
            Ok(json!({ "added": rule }))
        }
        "capture.mock.remove" => {
            let pattern_or_id = params
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing mock id or pattern".into()))?;
            let mut cfg = handle.capture.borrow().config.clone();
            let before = cfg.mock_rules.len();
            cfg.mock_rules
                .retain(|r| r.id != pattern_or_id && r.url_pattern != pattern_or_id);
            let removed = before.saturating_sub(cfg.mock_rules.len());
            handle.update_capture_config(cfg).await?;
            Ok(json!({ "removed": removed }))
        }
        "capture.mitm.list" => {
            let cfg = handle.capture.borrow().config.clone();
            Ok(json!({ "mitm_enabled": cfg.mitm_enabled, "hosts": cfg.mitm_hosts }))
        }
        "capture.mitm.add" => {
            let host = params
                .get("host")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing host pattern".into()))?;
            let mut cfg = handle.capture.borrow().config.clone();
            if !cfg.mitm_hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
                cfg.mitm_hosts.push(host.to_owned());
            }
            cfg.mitm_enabled = true;
            handle.update_capture_config(cfg.clone()).await?;
            Ok(json!({ "hosts": cfg.mitm_hosts }))
        }
        "capture.mitm.remove" => {
            let host = params
                .get("host")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing host".into()))?;
            let mut cfg = handle.capture.borrow().config.clone();
            cfg.mitm_hosts.retain(|h| !h.eq_ignore_ascii_case(host));
            handle.update_capture_config(cfg.clone()).await?;
            Ok(json!({ "hosts": cfg.mitm_hosts }))
        }
        "capture.throttle" => {
            let preset_raw = params
                .get("preset")
                .and_then(Value::as_str)
                .unwrap_or("off")
                .to_ascii_lowercase();
            let preset = match preset_raw.as_str() {
                "off" => ThrottlePreset::Off,
                "4g" | "fast4g" | "fast_4g" => ThrottlePreset::Fast4G,
                "3g" | "slow3g" | "slow_3g" => ThrottlePreset::Slow3G,
                "lossy" | "lossy_mobile" => ThrottlePreset::LossyMobile,
                _ => {
                    return Err(VelaError::Configuration(
                        "preset must be off, 4g, 3g, or lossy".into(),
                    ));
                }
            };
            let (latency_ms, bandwidth_kbps, packet_loss_pct) = preset.defaults();
            let target_client_ip = params
                .get("target_ip")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let mut cfg = handle.capture.borrow().config.clone();
            cfg.throttle = ThrottleConfig {
                preset,
                latency_ms,
                bandwidth_kbps,
                packet_loss_pct,
                target_client_ip,
            };
            handle.update_capture_config(cfg.clone()).await?;
            Ok(json!({ "throttle": cfg.throttle }))
        }
        "requests.list" => {
            let snap = handle.connections.borrow().clone();
            let host_f = params
                .get("host")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let proc_f = params
                .get("process")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let policy_f = params
                .get("policy")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let include_closed = params
                .get("closed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 500) as usize;
            let source = if include_closed {
                &snap.history
            } else {
                &snap.active
            };
            let items: Vec<Value> = source
                .iter()
                .filter(|c| {
                    let policy = c.chains.last().map(String::as_str).unwrap_or_default();
                    host_f
                        .as_deref()
                        .is_none_or(|h| c.host.to_ascii_lowercase().contains(h))
                        && proc_f
                            .as_deref()
                            .is_none_or(|p| c.process.to_ascii_lowercase().contains(p))
                        && policy_f
                            .as_deref()
                            .is_none_or(|pol| policy.to_ascii_lowercase().contains(pol))
                })
                .take(limit)
                .map(|c| {
                    let policy = c.chains.last().map(String::as_str).unwrap_or_default();
                    json!({
                        "id": c.id,
                        "host": c.host,
                        "port": c.port,
                        "process": c.process,
                        "device": c.device_label(),
                        "protocol": c.protocol().label(),
                        "rule": c.rule,
                        "rule_payload": c.rule_payload,
                        "policy": policy,
                        "chains": c.chains,
                        "upload": c.upload,
                        "download": c.download,
                    })
                })
                .collect();
            Ok(json!({
                "scope": if include_closed { "closed" } else { "active" },
                "total": source.len(),
                "count": items.len(),
                "items": items,
            }))
        }
        "policy.list" => {
            let proxies = handle.proxies.borrow().clone();
            let stability = handle.stability.borrow().clone();
            let groups: Vec<Value> = proxies
                .groups
                .iter()
                .map(|g| {
                    let nodes: Vec<Value> = g
                        .nodes
                        .iter()
                        .map(|n| {
                            let st = stability.nodes.iter().find(|s| s.name == n.name);
                            json!({
                                "name": n.name,
                                "protocol": n.protocol,
                                "delay_ms": n.delay_ms,
                                "avg_ms": st.and_then(|s| s.avg_ms),
                                "jitter_ms": st.and_then(|s| s.jitter_ms),
                                "success_pct": st.map(|s| s.success_pct),
                            })
                        })
                        .collect();
                    json!({
                        "name": g.name,
                        "kind": g.kind,
                        "selected": g.selected,
                        "nodes": nodes,
                    })
                })
                .collect();
            Ok(json!({ "groups": groups }))
        }
        "policy.select" => {
            let group = params
                .get("group")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing group".into()))?
                .to_owned();
            let node = params
                .get("node")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing node".into()))?
                .to_owned();
            handle.send(AppCommand::SelectProxy {
                group: group.clone(),
                node: node.clone(),
            })?;
            Ok(json!({ "group": group, "selected": node }))
        }
        "policy.test" => {
            if let Some(name) = params.get("name").and_then(Value::as_str) {
                handle.send(AppCommand::TestDelay {
                    name: name.to_owned(),
                })?;
                Ok(json!({ "testing": name }))
            } else {
                handle.send(AppCommand::TestAllDelays)?;
                Ok(json!({ "testing": "all" }))
            }
        }
        "rule.test" => {
            let target = params
                .get("target")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing target domain or IP".into()))?
                .to_owned();
            let preview = handle.preview_rule(target.clone()).await?;
            Ok(json!({
                "target": target,
                "matched": preview.matched.map(|m| json!({
                    "kind": m.kind,
                    "payload": m.payload,
                    "policy": m.policy,
                })),
                "unresolved": preview.unresolved.is_some(),
            }))
        }
        "rule.add" => {
            let rule = params
                .get("rule")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing rule line".into()))?
                .to_owned();
            let total = handle.add_quick_rule(rule.clone()).await?;
            Ok(json!({ "added": rule, "total_custom_rules": total }))
        }
        "dns.query" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing domain name".into()))?
                .to_owned();
            let kind = match params
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("A")
                .to_ascii_uppercase()
                .as_str()
            {
                "AAAA" => DnsRecordType::Aaaa,
                "CNAME" => DnsRecordType::Cname,
                "TXT" => DnsRecordType::Txt,
                "MX" => DnsRecordType::Mx,
                "NS" => DnsRecordType::Ns,
                "SRV" => DnsRecordType::Srv,
                "PTR" => DnsRecordType::Ptr,
                _ => DnsRecordType::A,
            };
            let resp = handle.query_dns(name.clone(), kind).await?;
            Ok(json!({
                "name": name,
                "status": resp.status,
                "answers": resp.answers.into_iter().map(|a| json!({
                    "name": a.name,
                    "ttl": a.ttl,
                    "data": a.data,
                })).collect::<Vec<_>>(),
            }))
        }
        "dns.flush" => {
            handle.flush_resolver_cache(ResolverCache::Dns).await?;
            let _ = handle.flush_resolver_cache(ResolverCache::FakeIp).await;
            Ok(json!({ "flushed": true }))
        }
        "dns.stream" => {
            let snap = handle.dns_stream.borrow().clone();
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 500) as usize;
            let items: Vec<_> = snap.events.iter().take(limit).cloned().collect();
            Ok(json!({ "total": snap.events.len(), "items": items }))
        }
        "check" => {
            if let Some(url) = params.get("url").and_then(Value::as_str) {
                let report = handle.probe_endpoint(url.to_owned()).await?;
                Ok(json!({
                    "target": report.target,
                    "proxy": {
                        "status": format!("{:?}", report.proxy.status),
                        "http_status": report.proxy.http_status,
                        "elapsed_ms": report.proxy.elapsed_ms,
                        "redirect": report.proxy.redirect,
                    },
                    "direct": {
                        "status": format!("{:?}", report.direct.status),
                        "http_status": report.direct.http_status,
                        "elapsed_ms": report.direct.elapsed_ms,
                        "redirect": report.direct.redirect,
                    }
                }))
            } else if let Some(proxy) = params.get("proxy").and_then(Value::as_str) {
                let report = handle.check_proxy_egress(proxy.to_owned()).await?;
                Ok(egress_json(&report))
            } else {
                let report = handle.check_egress().await?;
                Ok(egress_json(&report))
            }
        }
        "history" => {
            let days = params
                .get("days")
                .and_then(Value::as_u64)
                .unwrap_or(7)
                .clamp(1, 30) as usize;
            let snap = handle.traffic_history.borrow().clone();
            let (up, down, conns) = snap.window_totals(days);
            Ok(json!({
                "days": days,
                "upload_bytes": up,
                "download_bytes": down,
                "total_bytes": up + down,
                "connections": conns,
                "daily": snap.days.iter().take(days).collect::<Vec<_>>(),
            }))
        }
        "plugin.list" => {
            let settings = handle.settings.borrow().clone();
            serde_json::to_value(&settings.plugins).map_err(|_| VelaError::Response)
        }
        "plugin.set_enabled" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing plugin id".into()))?
                .to_owned();
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| VelaError::Configuration("missing enabled flag".into()))?;
            let snap = handle.set_plugin_enabled(id, enabled).await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.reload" => {
            let snap = handle.reload_plugins().await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.install" => {
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing plugin path".into()))?;
            let symlink = params
                .get("link")
                .or_else(|| params.get("symlink"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (plugin, snap) = handle
                .install_external_plugin(PathBuf::from(path), symlink)
                .await?;
            Ok(json!({
                "installed": plugin,
                "plugins": snap.plugins,
                "plugins_dir": snap.plugins_dir,
            }))
        }
        "plugin.remove" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing plugin id".into()))?
                .to_owned();
            let (removed, snap) = handle.remove_external_plugin(id.clone()).await?;
            Ok(json!({
                "id": id,
                "removed": removed,
                "plugins": snap.plugins,
            }))
        }
        "plugin.inspect" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing plugin id".into()))?;
            let snap = handle.settings.borrow().plugins.clone();
            let plugin = snap
                .plugins
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .ok_or_else(|| VelaError::Unavailable(format!("plugin `{id}` not found")))?;
            let mut out = json!({
                "plugin": plugin,
                "plugins_dir": snap.plugins_dir,
            });
            if id == vela_domain::PLUGIN_PROTOBUF {
                out["protobuf"] = json!({
                    "config_path": snap.protobuf_config_path,
                    "config": snap.protobuf_config,
                    "loaded_files": snap.protobuf_loaded_files,
                    "message_types": snap.protobuf_message_types,
                    "services": snap.protobuf_services,
                    "messages": snap.protobuf_messages,
                    "error": snap.protobuf_error,
                });
            }
            Ok(out)
        }
        "plugin.test" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing plugin id".into()))?
                .to_owned();
            let method = params
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("decode_payload")
                .to_owned();
            let call_params = params.get("params").cloned().unwrap_or_else(|| {
                json!({
                    "url": "https://api.example.test/v1/demo",
                    "method": "POST",
                    "direction": "response",
                    "content_type": "application/octet-stream",
                    "headers": [],
                    "payload_base64": "SGVsbG8gVmVsYQ=="
                })
            });
            handle.test_external_plugin(id, method, call_params).await
        }
        "plugin.protobuf.status" => {
            let snap = handle.settings.borrow().plugins.clone();
            Ok(json!({
                "config_path": snap.protobuf_config_path,
                "config": snap.protobuf_config,
                "loaded_files": snap.protobuf_loaded_files,
                "message_types": snap.protobuf_message_types,
                "services": snap.protobuf_services,
                "messages": snap.protobuf_messages,
                "error": snap.protobuf_error,
            }))
        }
        "plugin.protobuf.save" => {
            let yaml = params
                .get("yaml")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing protobuf yaml".into()))?
                .to_owned();
            let snap = handle.save_protobuf_yaml(yaml).await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.protobuf.add_dir" => {
            let dir = params
                .get("dir")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing dir path".into()))?
                .to_owned();
            let snap = handle.protobuf_add_dir(dir).await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.protobuf.remove_dir" => {
            let dir = params
                .get("dir")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing dir path".into()))?
                .to_owned();
            let snap = handle.protobuf_remove_dir(dir).await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.protobuf.add_mapping" => {
            let url = params
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VelaError::Configuration("missing mapping url pattern".into()))?
                .to_owned();
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("map-{}", url.len()));
            let method = params
                .get("method")
                .and_then(Value::as_str)
                .map(|m| m.trim().to_ascii_uppercase())
                .filter(|m| !m.is_empty());
            let request_type = params
                .get("request_type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let response_type = params
                .get("response_type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let snap = handle
                .protobuf_add_mapping(vela_domain::ProtobufEndpointMapping {
                    id,
                    matcher: vela_domain::TrafficMatcher {
                        url: Some(url),
                        method: method
                            .map(vela_domain::MethodFilter::Single)
                            .unwrap_or_default(),
                        ..Default::default()
                    },
                    request_type,
                    response_type,
                })
                .await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.protobuf.remove_mapping" => {
            let id = params
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing mapping id".into()))?
                .to_owned();
            let snap = handle.protobuf_remove_mapping(id).await?;
            serde_json::to_value(&snap).map_err(|_| VelaError::Response)
        }
        "plugin.protobuf.decode" => {
            use base64::Engine as _;
            let message_type = params
                .get("message_type")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let b64 = params
                .get("payload_base64")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing payload_base64".into()))?;
            let raw = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| VelaError::Configuration(format!("invalid base64 payload: {e}")))?;
            handle.protobuf_decode_sample(message_type, raw).await
        }
        "rules.list" => {
            let snap = handle.capture.borrow().clone();
            Ok(json!({
                "count": snap.rule_packs.len(),
                "packs": snap.rule_packs,
            }))
        }
        "rules.show" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing pack name".into()))?;
            let snap = handle.capture.borrow().clone();
            let pack = snap
                .rule_packs
                .iter()
                .find(|p| p.name == name)
                .ok_or_else(|| VelaError::Unavailable(format!("rule pack `{name}` not found")))?;
            serde_json::to_value(pack).map_err(|_| VelaError::Response)
        }
        "rules.from_capture" => {
            let id = params
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| VelaError::Configuration("missing capture id".into()))?;
            let snap = handle.capture.borrow().clone();
            let ex = snap
                .exchanges
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| VelaError::Unavailable(format!("capture #{id} not found")))?;
            let yaml = crate::exchange_to_yaml_pack(ex);
            Ok(json!({
                "capture_id": id,
                "yaml": yaml,
            }))
        }
        "rules.validate" => {
            let yaml = params
                .get("yaml")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing yaml".into()))?;
            let pack = crate::validate_rule_pack_yaml(yaml)?;
            Ok(json!({
                "valid": true,
                "name": pack.name,
                "rule_count": pack.rules.len(),
                "pack": pack,
            }))
        }
        "rules.test" => {
            let yaml = params
                .get("yaml")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing yaml".into()))?
                .to_owned();
            let input: vela_domain::RuleTestInput = params
                .get("input")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| VelaError::Configuration(format!("invalid test input: {e}")))?
                .unwrap_or_default();
            let res = handle.test_rule_pack_yaml(yaml, input).await?;
            serde_json::to_value(&res).map_err(|_| VelaError::Response)
        }
        "rules.apply" => {
            let yaml = params
                .get("yaml")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing yaml".into()))?
                .to_owned();
            let ephemeral = params
                .get("ephemeral")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ttl_secs = params.get("ttl_secs").and_then(Value::as_u64);
            let summary = handle
                .apply_rule_pack_yaml(yaml, ephemeral, ttl_secs)
                .await?;
            serde_json::to_value(&summary).map_err(|_| VelaError::Response)
        }
        "rules.set_enabled" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing pack name".into()))?
                .to_owned();
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| VelaError::Configuration("missing enabled".into()))?;
            let summary = handle.set_rule_pack_enabled(name, enabled).await?;
            serde_json::to_value(&summary).map_err(|_| VelaError::Response)
        }
        "rules.remove" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| VelaError::Configuration("missing pack name".into()))?
                .to_owned();
            let removed = handle.remove_rule_pack(name).await?;
            Ok(json!({ "removed": removed }))
        }
        "rules.clear_ephemeral" => {
            let cleared = handle.clear_ephemeral_rule_packs().await?;
            Ok(json!({ "cleared": cleared }))
        }
        "rules.reload" => {
            let count = handle.reload_rule_packs().await?;
            Ok(json!({ "loaded": count }))
        }
        _ => Err(VelaError::Configuration(format!("unknown IPC op: {op}"))),
    }
}

fn parse_capture_headers(val: Option<&Value>) -> Vec<CaptureHeader> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    if let Some(raw) = item.as_str() {
                        let (k, v) = raw.split_once(':')?;
                        Some(CaptureHeader {
                            name: k.trim().to_owned(),
                            value: v.trim().to_owned(),
                        })
                    } else {
                        Some(CaptureHeader {
                            name: item["name"].as_str()?.to_owned(),
                            value: item["value"].as_str().unwrap_or("").to_owned(),
                        })
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn egress_json(report: &vela_domain::EgressReport) -> Value {
    let exit_json = |res: &Result<vela_domain::ExitAddress, VelaError>| match res {
        Ok(addr) => json!({
            "ip": addr.ip.to_string(),
            "location": addr.location,
            "network": addr.network,
            "asn": addr.asn,
            "elapsed_ms": addr.elapsed_ms,
        }),
        Err(err) => json!({ "error": err.to_string() }),
    };
    json!({
        "proxy_name": report.proxy_name,
        "proxy_exit": exit_json(&report.address),
        "direct_exit": exit_json(&report.direct_address),
        "checks": report.checks.iter().map(|c| json!({
            "service": c.service,
            "category": format!("{:?}", c.category),
            "endpoint": c.endpoint,
            "status": format!("{:?}", c.status),
            "http_status": c.http_status,
            "elapsed_ms": c.elapsed_ms,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{RuntimeEngine, RuntimeOptions};

    #[tokio::test]
    async fn ipc_round_trip_serves_status_and_captures() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let sock = dir.path().join("test-vela.sock");
        let engine = RuntimeEngine::start_options(RuntimeOptions {
            mock: true,
            ..Default::default()
        })?;
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let sock_clone = sock.clone();
        let handle = engine.handle.clone();
        tokio::spawn(async move {
            let _ = serve_at(sock_clone, handle, &mut stop_rx).await;
        });
        for _ in 0..80 {
            if sock.exists()
                && engine.handle.settings.borrow().mock
                && !engine.handle.capture.borrow().exchanges.is_empty()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let status = send_ipc_request_to(&sock, "status", json!({})).await?;
        assert_eq!(status["mock"], json!(true));
        let captures = send_ipc_request_to(&sock, "capture.list", json!({ "limit": 10 })).await?;
        assert!(captures["count"].as_u64().unwrap_or(0) >= 1);

        let plugins = send_ipc_request_to(&sock, "plugin.list", json!({})).await?;
        assert!(
            plugins["plugins"]
                .as_array()
                .is_some_and(|arr| arr.len() >= 5)
        );

        let sample_yaml = r#"
version: 1
name: ipc-smoke-pack
enabled: true
priority: 10
rules:
  - id: patch-checkout
    match:
      method: POST
      url: "/^https://api\\.example\\.com/v1/checkout/"
    response:
      json_patch:
        discount_applied: true
"#;
        let validated =
            send_ipc_request_to(&sock, "rules.validate", json!({ "yaml": sample_yaml })).await?;
        assert_eq!(validated["valid"], json!(true));
        assert_eq!(validated["name"], json!("ipc-smoke-pack"));

        let tested = send_ipc_request_to(
            &sock,
            "rules.test",
            json!({
                "yaml": sample_yaml,
                "input": {
                    "method": "POST",
                    "url": "https://api.example.com/v1/checkout",
                    "status": 200,
                    "response_body": r#"{"ok":true}"#
                }
            }),
        )
        .await?;
        assert_eq!(tested["valid"], json!(true));
        assert!(
            tested["matched_hits"]
                .as_array()
                .is_some_and(|hits| !hits.is_empty())
        );

        let applied = send_ipc_request_to(
            &sock,
            "rules.apply",
            json!({
                "yaml": sample_yaml,
                "ephemeral": true,
                "ttl_secs": 300
            }),
        )
        .await?;
        assert_eq!(applied["name"], json!("ipc-smoke-pack"));

        let listed = send_ipc_request_to(&sock, "rules.list", json!({})).await?;
        assert!(
            listed["packs"].as_array().is_some_and(|packs| {
                packs.iter().any(|p| p["name"] == json!("ipc-smoke-pack"))
            })
        );

        let shown =
            send_ipc_request_to(&sock, "rules.show", json!({ "name": "ipc-smoke-pack" })).await?;
        assert_eq!(shown["name"], json!("ipc-smoke-pack"));
        assert!(
            shown["raw_yaml"]
                .as_str()
                .is_some_and(|y| y.contains("patch-checkout"))
        );

        let first_id = captures["items"][0]["id"].as_u64().unwrap_or(1);
        let generated =
            send_ipc_request_to(&sock, "rules.from_capture", json!({ "id": first_id })).await?;
        assert!(
            generated["yaml"]
                .as_str()
                .is_some_and(|y| y.contains("version: 1"))
        );

        let filtered = send_ipc_request_to(
            &sock,
            "capture.list",
            json!({ "protocol": "grpc", "limit": 10 }),
        )
        .await?;
        assert!(filtered["count"].as_u64().unwrap_or(0) >= 1);

        let body_substr = send_ipc_request_to(
            &sock,
            "capture.list",
            json!({ "body_query": "U_9842", "limit": 10 }),
        )
        .await?;
        assert!(body_substr["count"].as_u64().unwrap_or(0) >= 1);

        let body_regex_hit = send_ipc_request_to(
            &sock,
            "capture.list",
            json!({ "body_query": r#"/quota":\s*9999/i"#, "limit": 10 }),
        )
        .await?;
        assert!(body_regex_hit["count"].as_u64().unwrap_or(0) >= 1);

        let body_miss = send_ipc_request_to(
            &sock,
            "capture.list",
            json!({ "body_query": "definitely_no_such_body_token_xyz", "limit": 10 }),
        )
        .await?;
        assert_eq!(body_miss["count"].as_u64(), Some(0));

        let pb_status = send_ipc_request_to(&sock, "plugin.protobuf.status", json!({})).await?;
        assert!(pb_status["loaded_files"].as_u64().unwrap_or(0) >= 1);
        assert!(
            pb_status["services"]
                .as_array()
                .is_some_and(|s| s.iter().any(|v| v == "user.v1.UserService/GetProfile"))
        );

        // Scaffold, install (symlink), test, and remove an external plugin over IPC.
        let scaffold_dir = crate::scaffold_external_plugin(dir.path(), "ipc-ext-demo", "sh")?;
        let installed = send_ipc_request_to(
            &sock,
            "plugin.install",
            json!({ "path": scaffold_dir.to_string_lossy(), "link": true }),
        )
        .await?;
        assert_eq!(installed["installed"]["id"], json!("ext.ipc-ext-demo"));

        let plugin_test = send_ipc_request_to(
            &sock,
            "plugin.test",
            json!({ "id": "ext.ipc-ext-demo", "method": "rewrite_response" }),
        )
        .await?;
        assert_eq!(
            plugin_test["result"]["set_headers"]["X-Vela-External-Plugin"],
            json!("sh")
        );

        let removed =
            send_ipc_request_to(&sock, "plugin.remove", json!({ "id": "ext.ipc-ext-demo" }))
                .await?;
        assert_eq!(removed["removed"], json!(true));

        let cleared = send_ipc_request_to(&sock, "rules.clear_ephemeral", json!({})).await?;
        assert!(cleared["cleared"].as_u64().unwrap_or(0) >= 1);

        let _ = stop_tx.send(true);
        Ok(())
    }
}
