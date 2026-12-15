use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};
use vela_domain::{PLUGIN_ROUTING, PluginPreferences};
use vela_runtime::ipc::send_ipc_request_to;
use vela_runtime::{RuntimeEngine, RuntimeOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn free_local_port() -> TestResult<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

fn run_cli_raw(sock: &Path, args: &[&str]) -> TestResult<(bool, String, String)> {
    let bin = env!("CARGO_BIN_EXE_vela-cli");
    let output = std::process::Command::new(bin)
        .env("VELA_SOCKET", sock)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((output.status.success(), stdout, stderr))
}

#[tokio::test]
async fn replay_assertions_and_call_http_grpc_work_against_mock_runtime() -> TestResult {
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

    // 1. Replay assertions — PASSING case (mock exchange #9 is gRPC with decoded JSON body)
    let (ok, stdout, stderr) = run_cli_raw(
        &sock,
        &[
            "capture",
            "replay",
            "9",
            "--assert",
            "status=200",
            "--assert",
            "status=2xx",
            "--assert",
            "max_ms=5000",
            "--assert",
            "body.contains=u_9842",
            "--assert",
            "header.content-type=application/grpc",
            "--assert",
            "json.isVip=true",
            "--assert",
            "json.quota=9999",
            "--json",
        ],
    )?;
    assert!(
        ok,
        "expected replay assertions to pass\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let pass_json: Value = serde_json::from_str(&stdout)?;
    assert_eq!(pass_json["assertions"]["passed"], json!(true));
    assert_eq!(pass_json["assertions"]["total"], json!(7));
    assert_eq!(pass_json["assertions"]["failed_count"], json!(0));

    // 2. Replay assertions — FAILING case must exit non-zero and still print structured JSON report
    let (ok, stdout, _stderr) = run_cli_raw(
        &sock,
        &[
            "capture",
            "replay",
            "9",
            "--assert",
            "status=200",
            "--assert",
            "json.quota=1234",
            "--assert",
            "header.x-missing=yes",
            "--json",
        ],
    )?;
    assert!(
        !ok,
        "expected replay with failing assertions to exit non-zero"
    );
    let fail_json: Value = serde_json::from_str(&stdout)?;
    assert_eq!(fail_json["ok"], json!(false));
    assert_eq!(fail_json["assertions"]["passed"], json!(false));
    assert_eq!(fail_json["assertions"]["passed_count"], json!(1));
    assert_eq!(fail_json["assertions"]["failed_count"], json!(2));

    // 3. `vela call http` with inline header & body + `@file` body
    let body_file = dir.path().join("payload.json");
    std::fs::write(&body_file, r#"{"source":"file"}"#)?;
    let at_file = format!("@{}", body_file.display());
    let (ok, stdout, stderr) = run_cli_raw(
        &sock,
        &[
            "call",
            "http",
            "POST",
            "https://api.example.test/v1/demo",
            "-H",
            "Content-Type: application/json",
            "-d",
            &at_file,
            "--json",
        ],
    )?;
    assert!(
        ok,
        "vela call http failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let http_res: Value = serde_json::from_str(&stdout)?;
    assert_eq!(http_res["exchange"]["method"], json!("POST"));
    assert_eq!(
        http_res["exchange"]["url"],
        json!("https://api.example.test/v1/demo")
    );

    // 4. `vela call grpc-methods`
    let (ok, stdout, stderr) = run_cli_raw(&sock, &["call", "grpc-methods", "--json"])?;
    assert!(
        ok,
        "vela call grpc-methods failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let methods_res: Value = serde_json::from_str(&stdout)?;
    assert!(
        methods_res["methods"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "expected demo grpc methods in mock mode, got: {methods_res}"
    );

    // 5. `vela call grpc`
    let (ok, stdout, stderr) = run_cli_raw(
        &sock,
        &[
            "call",
            "grpc",
            "https://rpc.example.test",
            "user.v1.UserService/GetProfile",
            "-H",
            "x-client: vela-cli-e2e",
            "-d",
            r#"{"userId":"u_9842"}"#,
            "--json",
        ],
    )?;
    assert!(
        ok,
        "vela call grpc failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let grpc_res: Value = serde_json::from_str(&stdout)?;
    assert_eq!(grpc_res["exchange"]["method"], json!("POST"));
    assert!(
        grpc_res["exchange"]["path"]
            .as_str()
            .is_some_and(|p| p.contains("GetProfile")),
        "unexpected gRPC exchange: {grpc_res}"
    );

    // 6. `.vela` session export & import via CLI
    let session_path = dir.path().join("demo.vela");
    let session_str = session_path.to_string_lossy().into_owned();
    let (ok, stdout, stderr) = run_cli_raw(
        &sock,
        &["capture", "export-session", &session_str, "--json"],
    )?;
    assert!(
        ok,
        "export-session failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(session_path.exists(), ".vela archive file must be created");

    let (ok, stdout, stderr) = run_cli_raw(
        &sock,
        &["capture", "import-session", &session_str, "--json"],
    )?;
    assert!(
        ok,
        "import-session failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let import_res: Value = serde_json::from_str(&stdout)?;
    assert!(import_res["imported"].as_u64().unwrap_or(0) >= 1);

    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn vela_daemon_starts_ipc_and_capture_and_shuts_down_on_sigterm() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    // Run in standalone Analyzer mode (no routing sidecar).
    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    let capture_port = free_local_port()?;
    let capture_port_str = capture_port.to_string();
    let data_dir_str = data_home.to_string_lossy().into_owned();

    let bin = env!("CARGO_BIN_EXE_vela-cli");
    let mut child = Command::new(bin)
        .args([
            "daemon",
            "--capture-port",
            &capture_port_str,
            "--data-dir",
            &data_dir_str,
            "--json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let stdout = child.stdout.take().ok_or("missing daemon stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let ready_line = tokio::time::timeout(Duration::from_secs(15), lines.next_line())
        .await??
        .ok_or("daemon closed stdout before emitting ready banner")?;
    let ready: Value = serde_json::from_str(&ready_line)?;
    assert_eq!(ready["ready"], json!(true));
    assert_eq!(ready["capture"]["running"], json!(true));
    assert!(
        ready["capture"]["listen_addr"]
            .as_str()
            .is_some_and(|a| a.ends_with(&format!(":{capture_port}"))),
        "unexpected capture listen_addr: {ready}"
    );

    let sock = data_home.join("vela-ctl.sock");
    assert!(sock.exists(), "daemon IPC socket must exist");

    // Verify IPC control plane responds while daemon is running.
    let status = send_ipc_request_to(&sock, "status", json!({})).await?;
    assert_eq!(status["capture"]["running"], json!(true));

    // Send SIGTERM for graceful shutdown.
    let pid = child.id().ok_or("missing daemon pid")?;
    let kill_status = std::process::Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .status()?;
    assert!(kill_status.success(), "failed to send SIGTERM to daemon");

    let exit_status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await??;
    assert!(
        exit_status.success(),
        "vela daemon did not exit cleanly on SIGTERM: {exit_status:?}"
    );
    assert!(
        !sock.exists(),
        "daemon should remove control socket on clean shutdown"
    );

    Ok(())
}
