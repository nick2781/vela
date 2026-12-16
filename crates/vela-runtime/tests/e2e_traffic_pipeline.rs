use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use vela_domain::{
    CaptureAction, CaptureConfig, PLUGIN_ROUTING, PluginPreferences, ProtobufEndpointMapping,
    TrafficMatcher,
};
use vela_runtime::{RuntimeEngine, RuntimeOptions, ipc::send_ipc_request_to};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const SAMPLE_PROTO: &str = r#"syntax = "proto3";
package user.v1;

service UserService {
  rpc GetProfile (GetProfileRequest) returns (GetProfileResponse);
}

message GetProfileRequest {
  string user_id = 1;
}

message GetProfileResponse {
  string user_id = 1;
  string name = 2;
  bool is_vip = 3;
  int32 quota = 4;
}
"#;

/// Encodes `user.v1.GetProfileResponse { user_id: "u_42", name: "Nick", is_vip: false, quota: 100 }`
/// as raw protobuf wire bytes wrapped in a 5-byte gRPC uncompressed length-prefixed frame.
fn encode_initial_profile_grpc() -> Vec<u8> {
    let mut pb = Vec::new();
    pb.push(0x0a);
    pb.push(4);
    pb.extend_from_slice(b"u_42");
    pb.push(0x12);
    pb.push(4);
    pb.extend_from_slice(b"Nick");
    pb.push(0x18);
    pb.push(0);
    pb.push(0x20);
    pb.push(100);

    let mut frame = Vec::with_capacity(5 + pb.len());
    frame.push(0u8);
    frame.extend_from_slice(&(pb.len() as u32).to_be_bytes());
    frame.extend_from_slice(&pb);
    frame
}

fn free_local_port() -> TestResult<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

async fn start_upstream_server(mocked_hits: Arc<AtomicUsize>) -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();

    tokio::spawn(async move {
        let grpc_body = encode_initial_profile_grpc();
        while let Ok((mut stream, _)) = listener.accept().await {
            let grpc_body = grpc_body.clone();
            let mocked_hits = mocked_hits.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 * 1024];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or_default();
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let mut canary = String::new();
                for line in raw.lines().skip(1) {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.trim().eq_ignore_ascii_case("x-canary")
                    {
                        canary = v.trim().to_owned();
                    }
                }

                let (status_line, content_type, extra_header, body): (&str, &str, String, Vec<u8>) =
                    match path {
                        "/user.v1.UserService/GetProfile" => (
                            "HTTP/1.1 200 OK",
                            "application/grpc",
                            if canary.is_empty() {
                                String::new()
                            } else {
                                format!("X-Echo-Canary: {canary}\r\n")
                            },
                            grpc_body,
                        ),
                        "/custom/binary" => (
                            "HTTP/1.1 200 OK",
                            "application/x-vela-custom",
                            String::new(),
                            b"env=staging;region=ap-sg;flag=on".to_vec(),
                        ),
                        "/api/v1/mocked" => {
                            mocked_hits.fetch_add(1, Ordering::SeqCst);
                            (
                                "HTTP/1.1 200 OK",
                                "application/json",
                                String::new(),
                                br#"{"mocked":false,"source":"upstream"}"#.to_vec(),
                            )
                        }
                        _ => (
                            "HTTP/1.1 200 OK",
                            "application/json",
                            if canary.is_empty() {
                                String::new()
                            } else {
                                format!("X-Echo-Canary: {canary}\r\n")
                            },
                            br#"{"ok":true,"tier":"standard"}"#.to_vec(),
                        ),
                    };

                let head = format!(
                    "{status_line}\r\nContent-Type: {content_type}\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    Ok(port)
}

async fn wait_for_socket(sock: &Path) -> TestResult {
    for _ in 0..80 {
        if sock.exists() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("IPC socket did not appear at {}", sock.display()).into())
}

async fn wait_for_capture_count(
    handle: &vela_runtime::RuntimeHandle,
    min_count: usize,
) -> Vec<vela_domain::CapturedExchange> {
    for _ in 0..80 {
        let snap = handle.capture.borrow().clone();
        if snap.exchanges.len() >= min_count {
            return snap.exchanges.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    handle.capture.borrow().exchanges.clone()
}

#[tokio::test]
async fn live_e2e_capture_protobuf_yaml_rules_external_plugin_and_ipc() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    // Start in pure Traffic Analyzer mode (`vela.routing` disabled) so no routing sidecar is needed.
    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    // Write a real `.proto` schema directory inside the temp workspace.
    let proto_dir = dir.path().join("protos");
    std::fs::create_dir_all(&proto_dir)?;
    std::fs::write(proto_dir.join("user.proto"), SAMPLE_PROTO)?;

    let mocked_hits = Arc::new(AtomicUsize::new(0));
    let upstream_port = start_upstream_server(mocked_hits.clone()).await?;
    let capture_port = free_local_port()?;

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: Some(data_home.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    let sock = data_home.join("vela-ctl.sock");
    wait_for_socket(&sock).await?;

    // Wait for initial live runtime settings publish.
    for _ in 0..60 {
        if !handle.settings.borrow().plugins.plugins.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Verify built-in plugins remain always-on and non-toggleable even if a legacy plugins.json
    // listed `vela.routing` as disabled, and attempting to disable a built-in returns an error.
    let ipc_plugins = send_ipc_request_to(&sock, "plugin.list", json!({})).await?;
    let routing_entry = ipc_plugins["plugins"]
        .as_array()
        .and_then(|arr| arr.iter().find(|p| p["id"] == json!(PLUGIN_ROUTING)))
        .ok_or("vela.routing missing from plugin.list")?;
    assert_eq!(routing_entry["enabled"], json!(true));
    assert_eq!(routing_entry["toggleable"], json!(false));
    assert!(
        send_ipc_request_to(
            &sock,
            "plugin.set_enabled",
            json!({ "id": PLUGIN_ROUTING, "enabled": false }),
        )
        .await
        .is_err(),
        "disabling built-in plugin must fail"
    );

    // Enable the real Capture HTTP proxy (without touching macOS System Proxy).
    handle
        .update_capture_config(CaptureConfig {
            enabled: true,
            mitm_enabled: false,
            takeover_system_proxy: false,
            listen_port: capture_port,
            ..Default::default()
        })
        .await?;

    // Build real HTTP client routing through Vela's live Capture Proxy.
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::http(format!(
            "http://127.0.0.1:{capture_port}"
        ))?)
        .timeout(Duration::from_secs(5))
        .build()?;

    // --- Scenario A: Compile .proto directory + register mapping + live gRPC binary decode ---
    let pb_snap = handle
        .protobuf_add_dir(proto_dir.to_string_lossy().into_owned())
        .await?;
    assert!(
        pb_snap.protobuf_error.is_none(),
        "proto compile error: {:?}",
        pb_snap.protobuf_error
    );
    assert!(
        pb_snap
            .protobuf_services
            .iter()
            .any(|s| s == "user.v1.UserService/GetProfile")
    );
    handle
        .protobuf_add_mapping(ProtobufEndpointMapping {
            id: "user-get-profile".into(),
            matcher: TrafficMatcher {
                path: Some("*/user.v1.UserService/GetProfile*".into()),
                ..Default::default()
            },
            request_type: Some("user.v1.GetProfileRequest".into()),
            response_type: Some("user.v1.GetProfileResponse".into()),
        })
        .await?;

    let grpc_url = format!("http://127.0.0.1:{upstream_port}/user.v1.UserService/GetProfile");
    let resp_a = client
        .post(&grpc_url)
        .header("content-type", "application/grpc")
        .body(vec![0, 0, 0, 0, 0])
        .send()
        .await?;
    assert_eq!(resp_a.status(), 200);
    let raw_a = resp_a.bytes().await?;
    assert!(raw_a.len() > 5);

    let exchanges_a = wait_for_capture_count(&handle, 1).await;
    let ex_a = exchanges_a
        .first()
        .ok_or("missing captured gRPC exchange")?;
    assert_eq!(ex_a.protocol_tag.as_deref(), Some("gRPC"));
    assert_eq!(
        ex_a.decoded_response_type.as_deref(),
        Some("user.v1.GetProfileResponse")
    );
    let decoded_a: Value = serde_json::from_str(
        ex_a.decoded_response_body
            .as_deref()
            .ok_or("missing decoded gRPC response body")?,
    )?;
    assert_eq!(decoded_a["userId"], json!("u_42"));
    assert_eq!(decoded_a["name"], json!("Nick"));
    assert_eq!(decoded_a["quota"], json!(100));

    // --- Scenario B: Ephemeral YAML Rule Pack (Header Injection + Protobuf Binary json_patch + Before/After Diff) ---
    let yaml_pack = r#"version: 1
name: e2e-live-pack
description: Inject canary header, patch gRPC Protobuf response, and mock /api/v1/mocked
enabled: true
priority: 10
rules:
  - id: inject-canary
    enabled: true
    match:
      path: "*/user.v1.UserService/GetProfile*"
    request:
      set_headers:
        X-Canary: "true"
  - id: patch-vip-grpc
    enabled: true
    match:
      path: "*/user.v1.UserService/GetProfile*"
    response:
      set_headers:
        X-Vela-Patched: "grpc-vip"
      json_patch:
        isVip: true
        quota: 9999
  - id: mock-short-circuit
    enabled: true
    match:
      path: "/api/v1/mocked"
    mock:
      status: 201
      headers:
        Content-Type: "application/json"
        X-Mock-Source: "yaml-pack"
      body: '{"mocked":true,"env":"e2e"}'
"#;

    let applied = send_ipc_request_to(
        &sock,
        "rules.apply",
        json!({
            "yaml": yaml_pack,
            "ephemeral": true,
            "ttl_secs": 900
        }),
    )
    .await?;
    assert_eq!(applied["name"], json!("e2e-live-pack"));

    let resp_b = client
        .post(&grpc_url)
        .header("content-type", "application/grpc")
        .body(vec![0, 0, 0, 0, 0])
        .send()
        .await?;
    assert_eq!(resp_b.status(), 200);
    assert_eq!(
        resp_b
            .headers()
            .get("x-echo-canary")
            .and_then(|v| v.to_str().ok()),
        Some("true"),
        "upstream must receive injected X-Canary header"
    );
    assert_eq!(
        resp_b
            .headers()
            .get("x-vela-patched")
            .and_then(|v| v.to_str().ok()),
        Some("grpc-vip")
    );
    let patched_wire_bytes = resp_b.bytes().await?.to_vec();
    let decoded_wire = handle
        .protobuf_decode_sample(
            Some("user.v1.GetProfileResponse".into()),
            patched_wire_bytes,
        )
        .await?;
    assert_eq!(decoded_wire["json"]["isVip"], json!(true));
    assert_eq!(decoded_wire["json"]["quota"], json!(9999));
    assert_eq!(decoded_wire["json"]["name"], json!("Nick"));

    let exchanges_b = wait_for_capture_count(&handle, 2).await;
    let ex_b = exchanges_b
        .first()
        .ok_or("missing captured rewritten gRPC exchange")?;
    assert_eq!(ex_b.action, CaptureAction::Rewritten);
    assert!(
        ex_b.matched_rules
            .iter()
            .any(|h| h.rule_id == "inject-canary")
    );
    assert!(
        ex_b.matched_rules
            .iter()
            .any(|h| h.rule_id == "patch-vip-grpc")
    );
    let before_json: Value = serde_json::from_str(
        ex_b.original_response_body
            .as_deref()
            .ok_or("missing decoded Before Protobuf JSON")?,
    )?;
    let after_json: Value = serde_json::from_str(
        ex_b.decoded_response_body
            .as_deref()
            .ok_or("missing decoded After Protobuf JSON")?,
    )?;
    assert_eq!(before_json["quota"], json!(100));
    assert_eq!(after_json["quota"], json!(9999));
    assert_eq!(after_json["isVip"], json!(true));

    let grpc_list = send_ipc_request_to(
        &sock,
        "capture.list",
        json!({ "protocol": "grpc", "limit": 10 }),
    )
    .await?;
    assert!(grpc_list["count"].as_u64().unwrap_or(0) >= 2);
    let generated =
        send_ipc_request_to(&sock, "rules.from_capture", json!({ "id": ex_b.id })).await?;
    assert!(
        generated["yaml"]
            .as_str()
            .is_some_and(|y| y.contains("GetProfile"))
    );

    // --- Scenario C: Live YAML Short-Circuit Mock (must NOT hit upstream!) ---
    let mock_url = format!("http://127.0.0.1:{upstream_port}/api/v1/mocked");
    let resp_c = client.get(&mock_url).send().await?;
    assert_eq!(resp_c.status(), 201);
    assert_eq!(
        resp_c
            .headers()
            .get("x-mock-source")
            .and_then(|v| v.to_str().ok()),
        Some("yaml-pack")
    );
    let body_c: Value = resp_c.json().await?;
    assert_eq!(body_c, json!({ "mocked": true, "env": "e2e" }));
    assert_eq!(
        mocked_hits.load(Ordering::SeqCst),
        0,
        "short-circuit mock must not reach upstream"
    );
    let exchanges_c = wait_for_capture_count(&handle, 3).await;
    assert_eq!(exchanges_c[0].action, CaptureAction::Mocked);

    // --- Scenario D: Real External Python JSON-RPC Plugin ---
    let example_plugin_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins/custom-header-decoder")
        .canonicalize()?;
    let installed = send_ipc_request_to(
        &sock,
        "plugin.install",
        json!({ "path": example_plugin_dir.to_string_lossy(), "link": true }),
    )
    .await?;
    assert_eq!(
        installed["installed"]["id"],
        json!("ext.custom-header-decoder")
    );

    let test_out = send_ipc_request_to(
        &sock,
        "plugin.test",
        json!({
            "id": "ext.custom-header-decoder",
            "method": "decode_payload",
            "params": {
                "content_type": "application/x-vela-custom",
                "payload_base64": "YT0xO2I9Mg=="
            }
        }),
    )
    .await?;
    assert_eq!(test_out["result"]["protocol"], json!("VelaCustom"));
    assert_eq!(test_out["result"]["json"]["fields"]["a"], json!("1"));
    assert_eq!(test_out["result"]["json"]["fields"]["b"], json!("2"));

    let custom_url = format!("http://127.0.0.1:{upstream_port}/custom/binary");
    let resp_d = client.post(&custom_url).send().await?;
    assert_eq!(resp_d.status(), 200);
    assert_eq!(
        resp_d
            .headers()
            .get("x-vela-example-plugin")
            .and_then(|v| v.to_str().ok()),
        Some("custom-header-decoder")
    );
    let _ = resp_d.bytes().await?;
    let exchanges_d = wait_for_capture_count(&handle, 4).await;
    let ex_d = exchanges_d
        .first()
        .ok_or("missing captured custom plugin exchange")?;
    assert_eq!(ex_d.protocol_tag.as_deref(), Some("VelaCustom"));
    assert_eq!(ex_d.decoded_response_type.as_deref(), Some("KeyValueFrame"));
    let decoded_d: Value = serde_json::from_str(
        ex_d.decoded_response_body
            .as_deref()
            .ok_or("missing external plugin decoded response body")?,
    )?;
    assert_eq!(decoded_d["fields"]["env"], json!("staging"));
    assert_eq!(decoded_d["fields"]["region"], json!("ap-sg"));
    assert_eq!(decoded_d["fields"]["flag"], json!("on"));

    send_ipc_request_to(
        &sock,
        "plugin.set_enabled",
        json!({ "id": "ext.custom-header-decoder", "enabled": false }),
    )
    .await?;
    let resp_d2 = client.post(&custom_url).send().await?;
    assert!(resp_d2.headers().get("x-vela-example-plugin").is_none());
    let _ = resp_d2.bytes().await?;

    let removed = send_ipc_request_to(
        &sock,
        "plugin.remove",
        json!({ "id": "ext.custom-header-decoder" }),
    )
    .await?;
    assert_eq!(removed["removed"], json!(true));

    // --- Scenario E: Clear ephemeral YAML packs -> traffic returns to unmodified upstream ---
    let cleared = send_ipc_request_to(&sock, "rules.clear_ephemeral", json!({})).await?;
    assert_eq!(cleared["cleared"], json!(1));

    let resp_e = client
        .post(&grpc_url)
        .header("content-type", "application/grpc")
        .body(vec![0, 0, 0, 0, 0])
        .send()
        .await?;
    assert!(resp_e.headers().get("x-vela-patched").is_none());
    let clean_wire = resp_e.bytes().await?.to_vec();
    let decoded_clean = handle
        .protobuf_decode_sample(Some("user.v1.GetProfileResponse".into()), clean_wire)
        .await?;
    assert_eq!(decoded_clean["json"]["quota"], json!(100));

    handle.shutdown().await;
    Ok(())
}
