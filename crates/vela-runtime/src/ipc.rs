//! Local private IPC control plane (`vela-ctl.sock`) powering the AI-friendly `vela` CLI.
use crate::RuntimeHandle;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tokio::sync::watch;
use vela_domain::{
    AppCommand, DnsRecordType, MockRule, OutboundMode, ResolverCache, ThrottleConfig,
    ThrottlePreset, VelaError, export_har,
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
    // If running inside Vela.app, prefer the canonical app bundle path if available.
    if exe.to_string_lossy().contains("Vela.app/Contents/MacOS") {
        let app_bin = PathBuf::from("/Applications/Vela.app/Contents/MacOS/vela");
        if app_bin.exists() {
            return app_bin;
        }
    }
    exe.to_path_buf()
}

#[cfg(unix)]
pub(crate) fn spawn_server(handle: RuntimeHandle, mut stop: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let Ok(path) = control_socket_path() else {
            return;
        };
        if let Err(err) = serve_at(path, handle, &mut stop).await {
            tracing::warn!(%err, "local IPC control server exited");
        }
    });
}

#[cfg(not(unix))]
pub(crate) fn spawn_server(_handle: RuntimeHandle, _stop: watch::Receiver<bool>) {}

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
                    let resp = match serde_json::from_str::<IpcRequest>(line.trim()) {
                        Ok(req) => match dispatch(&handle, &req.op, &req.params).await {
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
                        },
                        Err(err) => IpcResponse {
                            ok: false,
                            data: None,
                            error: Some(format!("invalid request: {err}")),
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
            let host_f = params
                .get("host")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let method_f = params
                .get("method")
                .and_then(Value::as_str)
                .map(str::to_ascii_uppercase);
            let status_f = params
                .get("status")
                .and_then(Value::as_u64)
                .map(|s| s as u16);
            let action_f = params
                .get("action")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            let client_f = params.get("client_ip").and_then(Value::as_str);
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 500) as usize;

            let items: Vec<Value> = snap
                .exchanges
                .iter()
                .filter(|ex| {
                    host_f.as_deref().is_none_or(|h| {
                        ex.host.to_ascii_lowercase().contains(h)
                            || ex.url.to_ascii_lowercase().contains(h)
                    }) && method_f
                        .as_deref()
                        .is_none_or(|m| ex.method.eq_ignore_ascii_case(m))
                        && status_f.is_none_or(|s| ex.status == Some(s))
                        && action_f
                            .as_deref()
                            .is_none_or(|a| ex.action.label().eq_ignore_ascii_case(a))
                        && client_f.is_none_or(|ip| ex.client_ip == ip)
                })
                .take(limit)
                .map(|ex| {
                    json!({
                        "id": ex.id,
                        "time": ex.local_time,
                        "client_ip": ex.client_ip,
                        "method": ex.method,
                        "status": ex.status,
                        "host": ex.host,
                        "path": ex.path,
                        "url": ex.url,
                        "elapsed_ms": ex.elapsed_ms,
                        "action": ex.action.label(),
                        "request_bytes": ex.request_bytes,
                        "response_bytes": ex.response_bytes,
                        "note": ex.note,
                    })
                })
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
                "curl": ex.to_curl(),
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
            let mut cfg = handle.capture.borrow().config.clone();
            let rule = MockRule {
                id: format!("mock-{}", cfg.mock_rules.len() + 1),
                enabled: true,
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
        _ => Err(VelaError::Configuration(format!("unknown IPC op: {op}"))),
    }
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
        for _ in 0..40 {
            if sock.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let status = send_ipc_request_to(&sock, "status", json!({})).await?;
        assert_eq!(status["mock"], json!(true));
        let captures = send_ipc_request_to(&sock, "capture.list", json!({ "limit": 10 })).await?;
        assert!(captures["count"].as_u64().unwrap_or(0) >= 1);
        let _ = stop_tx.send(true);
        Ok(())
    }
}
