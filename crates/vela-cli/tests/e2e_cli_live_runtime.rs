use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use vela_domain::{CaptureConfig, PLUGIN_ROUTING, PluginPreferences};
use vela_runtime::{RuntimeEngine, RuntimeOptions};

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

fn encode_initial_profile_grpc() -> Vec<u8> {
    let mut pb = Vec::new();
    pb.extend_from_slice(&[0x0a, 4]);
    pb.extend_from_slice(b"u_99");
    pb.extend_from_slice(&[0x12, 5]);
    pb.extend_from_slice(b"Alice");
    pb.extend_from_slice(&[0x18, 0]);
    pb.extend_from_slice(&[0x20, 50]);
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

async fn start_upstream_grpc_server() -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();

    tokio::spawn(async move {
        let body = encode_initial_profile_grpc();
        while let Ok((mut stream, _)) = listener.accept().await {
            let body = body.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let _ = stream.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/grpc\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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

fn run_cli(sock: &Path, args: &[&str], stdin_data: Option<&str>) -> TestResult<String> {
    let bin = env!("CARGO_BIN_EXE_vela-cli");
    let mut cmd = Command::new(bin);
    cmd.env("VELA_SOCKET", sock)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn()?;
    if let Some(input) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin.write_all(input.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "vela-cli {:?} failed (status={:?})\nstdout:\n{}\nstderr:\n{}",
        args,
        output.status,
        stdout,
        stderr
    );
    Ok(stdout)
}

#[tokio::test]
async fn real_vela_cli_binary_controls_live_runtime_end_to_end() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    // Start in pure Analyzer mode (no routing sidecar).
    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    let proto_dir = dir.path().join("protos");
    std::fs::create_dir_all(&proto_dir)?;
    std::fs::write(proto_dir.join("user.proto"), SAMPLE_PROTO)?;

    let upstream_port = start_upstream_grpc_server().await?;
    let capture_port = free_local_port()?;

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: Some(data_home.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    let sock = data_home.join("vela-ctl.sock");

    for _ in 0..80 {
        if sock.exists() && !handle.settings.borrow().plugins.plugins.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(sock.exists(), "IPC socket must exist");

    handle
        .update_capture_config(CaptureConfig {
            enabled: true,
            mitm_enabled: false,
            takeover_system_proxy: false,
            listen_port: capture_port,
            ..Default::default()
        })
        .await?;

    // 1. `vela-cli plugin list --json` (built-in plugins stay always-on and non-toggleable)
    let plugins_out: Value =
        serde_json::from_str(&run_cli(&sock, &["plugin", "list", "--json"], None)?)?;
    assert!(plugins_out["plugins"].as_array().is_some_and(|arr| {
        arr.iter().any(|p| {
            p["id"] == json!(PLUGIN_ROUTING)
                && p["enabled"] == json!(true)
                && p["toggleable"] == json!(false)
        })
    }));
    let disable_builtin = Command::new(env!("CARGO_BIN_EXE_vela-cli"))
        .env("VELA_SOCKET", &sock)
        .args(["plugin", "disable", PLUGIN_ROUTING, "--json"])
        .output()?;
    assert!(
        !disable_builtin.status.success(),
        "disabling a built-in plugin via CLI must fail"
    );
    let disable_stdout = String::from_utf8_lossy(&disable_builtin.stdout);
    assert!(
        disable_stdout.contains("Built-in plugins are always active and cannot be disabled"),
        "unexpected error output: {disable_stdout}"
    );

    // 2. `vela-cli plugin protobuf add-dir` + `add-mapping` + `status`
    let proto_dir_str = proto_dir.to_string_lossy().into_owned();
    let _ = run_cli(
        &sock,
        &["plugin", "protobuf", "add-dir", &proto_dir_str, "--json"],
        None,
    )?;
    let _ = run_cli(
        &sock,
        &[
            "plugin",
            "protobuf",
            "add-mapping",
            "--url",
            "*/user.v1.UserService/GetProfile*",
            "--req",
            "user.v1.GetProfileRequest",
            "--res",
            "user.v1.GetProfileResponse",
            "--json",
        ],
        None,
    )?;
    let pb_status: Value = serde_json::from_str(&run_cli(
        &sock,
        &["plugin", "protobuf", "status", "--json"],
        None,
    )?)?;
    assert!(pb_status["loaded_files"].as_u64().unwrap_or(0) >= 1);
    assert!(
        pb_status["services"]
            .as_array()
            .is_some_and(|s| s.iter().any(|v| v == "user.v1.UserService/GetProfile"))
    );

    // 3. `vela-cli rules apply - --ephemeral --ttl 15m --json` (stdin YAML!)
    let yaml = r#"version: 1
name: e2e-cli-pack
enabled: true
priority: 10
rules:
  - id: cli-patch-vip
    enabled: true
    match:
      path: "*/user.v1.UserService/GetProfile*"
    response:
      set_headers:
        X-CLI-Rule: "active"
      json_patch:
        isVip: true
        quota: 777
"#;
    let applied: Value = serde_json::from_str(&run_cli(
        &sock,
        &[
            "rules",
            "apply",
            "-",
            "--ephemeral",
            "--ttl",
            "15m",
            "--json",
        ],
        Some(yaml),
    )?)?;
    assert_eq!(applied["name"], json!("e2e-cli-pack"));

    let listed: Value = serde_json::from_str(&run_cli(&sock, &["rules", "list", "--json"], None)?)?;
    assert!(
        listed["packs"]
            .as_array()
            .is_some_and(|packs| packs.iter().any(|p| p["name"] == json!("e2e-cli-pack")))
    );

    // 4. Send a real gRPC HTTP request through the live Capture Proxy.
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::http(format!(
            "http://127.0.0.1:{capture_port}"
        ))?)
        .timeout(Duration::from_secs(5))
        .build()?;
    let resp = client
        .post(format!(
            "http://127.0.0.1:{upstream_port}/user.v1.UserService/GetProfile"
        ))
        .header("content-type", "application/grpc")
        .body(vec![0, 0, 0, 0, 0])
        .send()
        .await?;
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("x-cli-rule")
            .and_then(|v| v.to_str().ok()),
        Some("active")
    );
    let _ = resp.bytes().await?;

    for _ in 0..40 {
        if !handle.capture.borrow().exchanges.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 5. `vela-cli capture list --protocol grpc --json`
    let cap_list: Value = serde_json::from_str(&run_cli(
        &sock,
        &["capture", "list", "--protocol", "grpc", "--json"],
        None,
    )?)?;
    assert!(cap_list["count"].as_u64().unwrap_or(0) >= 1);
    let ex_id = cap_list["items"][0]["id"]
        .as_u64()
        .ok_or("missing exchange id")?;
    let ex_id_str = ex_id.to_string();

    // 6. `vela-cli capture show <id> --format decoded` (pipeable JSON) and `--diff`
    let decoded_out = run_cli(
        &sock,
        &["capture", "show", &ex_id_str, "--format", "decoded"],
        None,
    )?;
    let decoded_json: Value = serde_json::from_str(&decoded_out)?;
    assert_eq!(decoded_json["isVip"], json!(true));
    assert_eq!(decoded_json["quota"], json!(777));
    assert_eq!(decoded_json["name"], json!("Alice"));

    let diff_out = run_cli(&sock, &["capture", "show", &ex_id_str, "--diff"], None)?;
    assert!(diff_out.contains("user.v1.GetProfileResponse"));
    assert!(diff_out.contains("50") && diff_out.contains("777"));

    // 7. `vela-cli rules from-capture <id>`
    let generated_yaml = run_cli(&sock, &["rules", "from-capture", &ex_id_str], None)?;
    assert!(generated_yaml.contains("version: 1"));
    assert!(generated_yaml.contains("GetProfile"));

    // 8. `vela-cli plugin new` + `--install --link` + `plugin test` + `plugin disable` + `plugin remove`
    let ext_parent = dir.path().join("ext-dev");
    std::fs::create_dir_all(&ext_parent)?;
    let ext_parent_str = ext_parent.to_string_lossy().into_owned();
    let scaffolded: Value = serde_json::from_str(&run_cli(
        &sock,
        &[
            "plugin",
            "new",
            "cli-demo-ext",
            "--lang",
            "python",
            "--dir",
            &ext_parent_str,
            "--install",
            "--link",
            "--json",
        ],
        None,
    )?)?;
    assert_eq!(scaffolded["installed"]["id"], json!("ext.cli-demo-ext"));

    let tested: Value = serde_json::from_str(&run_cli(
        &sock,
        &[
            "plugin",
            "test",
            "ext.cli-demo-ext",
            "--method",
            "rewrite_response",
            "--json",
        ],
        None,
    )?)?;
    assert_eq!(
        tested["result"]["set_headers"]["X-Vela-Plugin-Res"],
        json!("active")
    );

    let _ = run_cli(
        &sock,
        &["plugin", "disable", "ext.cli-demo-ext", "--json"],
        None,
    )?;
    let removed: Value = serde_json::from_str(&run_cli(
        &sock,
        &["plugin", "remove", "ext.cli-demo-ext", "--json"],
        None,
    )?)?;
    assert_eq!(removed["removed"], json!(true));

    // Verify all 9 built-in official plugins in `plugin list` and multi-lang scaffolding (`node`, `go`, `rust`, `shell`).
    let listed: Value =
        serde_json::from_str(&run_cli(&sock, &["plugin", "list", "--json"], None)?)?;
    let plugin_ids: Vec<&str> = listed["plugins"]
        .as_array()
        .map(|arr| arr.iter().filter_map(|p| p["id"].as_str()).collect())
        .unwrap_or_default();
    for expected in [
        "vela.capture",
        "vela.routing",
        "vela.diagnostics",
        "vela.rules.yaml",
        "vela.decoder.protobuf",
        "vela.decoder.sse",
        "vela.decoder.jwt",
        "vela.decoder.graphql",
        "vela.tools.codec",
    ] {
        assert!(
            plugin_ids.contains(&expected),
            "missing built-in plugin `{expected}` in `vela plugin list`"
        );
    }
    for lang in ["node", "go", "rust", "shell"] {
        let slug = format!("cli-demo-{lang}");
        let created: Value = serde_json::from_str(&run_cli(
            &sock,
            &[
                "plugin",
                "new",
                &slug,
                "--lang",
                lang,
                "--dir",
                &ext_parent_str,
                "--json",
            ],
            None,
        )?)?;
        let created_dir = std::path::PathBuf::from(created["created"].as_str().unwrap_or(""));
        assert!(
            created_dir.join("plugin.toml").is_file(),
            "missing plugin.toml for --lang {lang}"
        );
    }

    // 9. `vela-cli rules clear-ephemeral --json`
    let cleared: Value = serde_json::from_str(&run_cli(
        &sock,
        &["rules", "clear-ephemeral", "--json"],
        None,
    )?)?;
    assert_eq!(cleared["cleared"], json!(1));

    handle.shutdown().await;
    Ok(())
}
