use base64::Engine as _;
use serde_json::{Value, json};
use std::{collections::BTreeSet, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};
use vela_runtime::{RuntimeEngine, RuntimeOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

async fn send_rpc(
    stdin: &mut tokio::process::ChildStdin,
    stdout_lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    payload: &Value,
) -> TestResult<Value> {
    let mut encoded = serde_json::to_string(payload)?;
    encoded.push('\n');
    stdin.write_all(encoded.as_bytes()).await?;
    stdin.flush().await?;
    let line = tokio::time::timeout(Duration::from_secs(10), stdout_lines.next_line())
        .await??
        .ok_or("MCP server closed stdout unexpectedly")?;
    Ok(serde_json::from_str(&line)?)
}

fn parse_tool_json(resp: &Value) -> TestResult<Value> {
    assert_eq!(
        resp["result"]["isError"],
        json!(false),
        "expected tool call success, got: {resp}"
    );
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .ok_or("missing content[0].text in MCP tool response")?;
    Ok(serde_json::from_str(text)?)
}

#[tokio::test]
async fn real_vela_mcp_binary_serves_tools_over_stdio_against_mock_runtime() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();
    let sock = data_home.join("vela-ctl.sock");

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: true,
        data_home: Some(data_home),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();

    for _ in 0..80 {
        if sock.exists()
            && handle.settings.borrow().mock
            && !handle.capture.borrow().exchanges.is_empty()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(sock.exists(), "mock runtime IPC socket must exist");

    let bin = env!("CARGO_BIN_EXE_vela-cli");
    let mut child = Command::new(bin)
        .env("VELA_SOCKET", &sock)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut stdin = child.stdin.take().ok_or("missing child stdin")?;
    let stdout = child.stdout.take().ok_or("missing child stdout")?;
    let stderr = child.stderr.take().ok_or("missing child stderr")?;
    let mut stdout_lines = BufReader::new(stdout).lines();

    // 1. initialize
    let init = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "e2e-mcp-test", "version": "1.0.0" }
            }
        }),
    )
    .await?;
    assert_eq!(init["jsonrpc"], json!("2.0"));
    assert_eq!(init["id"], json!(1));
    assert_eq!(init["result"]["protocolVersion"], json!("2024-11-05"));
    assert_eq!(init["result"]["serverInfo"]["name"], json!("vela"));
    assert!(init["result"]["capabilities"]["tools"].is_object());

    // 2. notifications/initialized (must emit nothing) followed immediately by ping
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .await?;
    stdin.flush().await?;
    let ping = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "ping"
        }),
    )
    .await?;
    assert_eq!(ping["id"], json!(2));
    assert_eq!(ping["result"], json!({}));

    // 3. tools/list — assert all 9 tools exist with inputSchema
    let tools_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/list"
        }),
    )
    .await?;
    let tools = tools_resp["result"]["tools"]
        .as_array()
        .ok_or("tools/list must return an array")?;
    let names: BTreeSet<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let expected: BTreeSet<&str> = [
        "vela_status",
        "vela_capture_list",
        "vela_capture_inspect",
        "vela_capture_replay",
        "vela_rule_apply_ttl",
        "vela_rule_list",
        "vela_rule_clear_ephemeral",
        "vela_proto_decode",
        "vela_route_check",
        "vela_client_http",
        "vela_client_grpc",
    ]
    .into_iter()
    .collect();
    assert_eq!(names, expected);
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], json!("object"));
    }

    // 4. tools/call: vela_status
    let status_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "vela_status",
                "arguments": {}
            }
        }),
    )
    .await?;
    let status = parse_tool_json(&status_resp)?;
    assert_eq!(status["mock"], json!(true));
    assert_eq!(status["capture"]["running"], json!(true));

    // 5. tools/call: vela_capture_list (default + body_query substring + body_query regex + miss)
    let list_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_list",
                "arguments": { "limit": 10 }
            }
        }),
    )
    .await?;
    let listed = parse_tool_json(&list_resp)?;
    assert!(listed["count"].as_u64().unwrap_or(0) >= 1);
    let first_id = listed["items"][0]["id"]
        .as_u64()
        .ok_or("missing capture id")?;

    let body_hit_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_list",
                "arguments": {
                    "protocol": "grpc",
                    "body_query": "U_9842",
                    "limit": 10
                }
            }
        }),
    )
    .await?;
    let body_hit = parse_tool_json(&body_hit_resp)?;
    assert!(body_hit["count"].as_u64().unwrap_or(0) >= 1);

    let body_regex_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_list",
                "arguments": {
                    "body_query": r#"/quota":\s*9999/i"#,
                    "limit": 10
                }
            }
        }),
    )
    .await?;
    let body_regex_hit = parse_tool_json(&body_regex_resp)?;
    assert!(body_regex_hit["count"].as_u64().unwrap_or(0) >= 1);

    let body_miss_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_list",
                "arguments": {
                    "body_query": "nonexistent_sentinel_payload_999"
                }
            }
        }),
    )
    .await?;
    let body_miss = parse_tool_json(&body_miss_resp)?;
    assert_eq!(body_miss["count"].as_u64(), Some(0));

    // 6. tools/call: vela_capture_inspect & vela_capture_replay
    let inspect_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_inspect",
                "arguments": { "id": first_id }
            }
        }),
    )
    .await?;
    let inspected = parse_tool_json(&inspect_resp)?;
    assert_eq!(inspected["exchange"]["id"], json!(first_id));

    let replay_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "vela_capture_replay",
                "arguments": { "id": first_id }
            }
        }),
    )
    .await?;
    let replayed = parse_tool_json(&replay_resp)?;
    assert_eq!(replayed["replayed_from"], json!(first_id));

    // 7. tools/call: vela_rule_apply_ttl (default 15m TTL) + vela_rule_list
    let sample_yaml = r#"version: 1
name: mcp-ephemeral-pack
enabled: true
priority: 10
rules:
  - id: mcp-mock-flags
    match:
      url: "*/v1/mcp-demo*"
    mock:
      status: 200
      body: '{"mcp":true}'
"#;
    let apply_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "vela_rule_apply_ttl",
                "arguments": {
                    "yaml": sample_yaml
                }
            }
        }),
    )
    .await?;
    let applied = parse_tool_json(&apply_resp)?;
    assert_eq!(applied["name"], json!("mcp-ephemeral-pack"));

    let rules_list_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "vela_rule_list",
                "arguments": {}
            }
        }),
    )
    .await?;
    let rules_list = parse_tool_json(&rules_list_resp)?;
    assert!(rules_list["packs"].as_array().is_some_and(|packs| {
        packs
            .iter()
            .any(|p| p["name"] == json!("mcp-ephemeral-pack"))
    }));

    // Invalid YAML returns MCP isError: true
    let bad_yaml_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "vela_rule_apply_ttl",
                "arguments": {
                    "yaml": "not: [valid: yaml"
                }
            }
        }),
    )
    .await?;
    assert_eq!(bad_yaml_resp["result"]["isError"], json!(true));

    // 8. tools/call: vela_rule_clear_ephemeral
    let clear_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "vela_rule_clear_ephemeral",
                "arguments": {}
            }
        }),
    )
    .await?;
    let cleared = parse_tool_json(&clear_resp)?;
    assert!(cleared["cleared"].as_u64().unwrap_or(0) >= 1);

    let rules_after_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "vela_rule_list",
                "arguments": {}
            }
        }),
    )
    .await?;
    let rules_after = parse_tool_json(&rules_after_resp)?;
    assert!(rules_after["packs"].as_array().is_some_and(|packs| {
        !packs
            .iter()
            .any(|p| p["name"] == json!("mcp-ephemeral-pack"))
    }));

    // 9. tools/call: vela_proto_decode (schema-less wire decode)
    // Protobuf field 1 (string) = "vela" -> [0x0a, 0x04, b'v', b'e', b'l', b'a']
    let sample_pb_b64 = base64::engine::general_purpose::STANDARD.encode(b"\x0a\x04vela");
    let proto_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "vela_proto_decode",
                "arguments": {
                    "payload_base64": sample_pb_b64
                }
            }
        }),
    )
    .await?;
    let proto_decoded = parse_tool_json(&proto_resp)?;
    assert!(proto_decoded.is_object());

    // 10. tools/call: vela_route_check
    let check_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": {
                "name": "vela_route_check",
                "arguments": {}
            }
        }),
    )
    .await?;
    let route_check = parse_tool_json(&check_resp)?;
    assert!(route_check["checks"].is_array());

    // 11. tools/call: vela_client_http
    let http_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "tools/call",
            "params": {
                "name": "vela_client_http",
                "arguments": {
                    "method": "POST",
                    "url": "https://api.example.test/v1/mcp-http",
                    "headers": ["Content-Type: application/json"],
                    "body": "{\"ping\":true}"
                }
            }
        }),
    )
    .await?;
    let http_call = parse_tool_json(&http_resp)?;
    assert_eq!(http_call["exchange"]["method"], json!("POST"));
    assert_eq!(
        http_call["exchange"]["url"],
        json!("https://api.example.test/v1/mcp-http")
    );

    // 12. tools/call: vela_client_grpc
    let grpc_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "tools/call",
            "params": {
                "name": "vela_client_grpc",
                "arguments": {
                    "endpoint": "https://rpc.example.test",
                    "service_method": "user.v1.UserService/GetProfile",
                    "headers": ["x-agent: mcp-test"],
                    "body_json": "{\"userId\":\"u_9842\"}"
                }
            }
        }),
    )
    .await?;
    let grpc_call = parse_tool_json(&grpc_resp)?;
    assert!(
        grpc_call["exchange"]["path"]
            .as_str()
            .is_some_and(|p| p.contains("GetProfile")),
        "unexpected gRPC MCP result: {grpc_call}"
    );

    // 13. Unknown tool -> JSON-RPC -32602
    let unknown_resp = send_rpc(
        &mut stdin,
        &mut stdout_lines,
        &json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "vela_unknown_tool",
                "arguments": {}
            }
        }),
    )
    .await?;
    assert_eq!(unknown_resp["error"]["code"], json!(-32602));

    // Close stdin and verify clean exit with zero stderr noise
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await??;
    assert!(status.success(), "vela-cli mcp exited with {status:?}");

    let mut stderr_buf = String::new();
    let mut stderr_reader = BufReader::new(stderr);
    while stderr_reader.read_line(&mut stderr_buf).await? > 0 {}
    assert!(
        stderr_buf.trim().is_empty(),
        "unexpected stderr from vela-cli mcp: {stderr_buf}"
    );

    handle.shutdown().await;
    Ok(())
}
