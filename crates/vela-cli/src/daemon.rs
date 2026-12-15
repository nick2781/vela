//! Headless daemon runner (`vela daemon`).
//!
//! Boots the Vela runtime (local IPC control socket `vela-ctl.sock`, Capture Proxy,
//! YAML Rule Packs, and Protobuf/External Plugin pipelines) without initializing GPUI,
//! emits a ready status banner (to stderr by default, or single-line JSON to stdout
//! when `--json` is set), and shuts down cleanly on Ctrl-C / SIGTERM.

use anyhow::{Result, bail};
use serde_json::json;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;
use vela_runtime::ipc::{control_socket_path, send_ipc_request_to};
use vela_runtime::{RuntimeEngine, RuntimeOptions};

pub struct DaemonOptions {
    pub capture_port: Option<u16>,
    pub mitm: bool,
    pub no_capture: bool,
    pub data_dir: Option<PathBuf>,
    pub json_output: bool,
}

pub async fn run_daemon(opts: DaemonOptions) -> Result<()> {
    let sock_path = match &opts.data_dir {
        Some(dir) => dir.join("vela-ctl.sock"),
        None => control_socket_path().map_err(|e| anyhow::anyhow!("{e}"))?,
    };

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: opts.data_dir.clone(),
        ..Default::default()
    })
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    let handle = engine.handle.clone();

    // Wait for runtime initialization and IPC socket readiness.
    let mut ready = false;
    for _ in 0..400 {
        let settings = handle.settings.borrow().clone();
        if sock_path.exists() && !settings.plugins.plugins.is_empty() {
            ready = true;
            break;
        }
        if settings.plugins.plugins.is_empty()
            && let Some(err) = settings.error.as_deref()
        {
            handle.shutdown().await;
            drop(engine);
            bail!("Vela daemon failed to initialize: {err}");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    if !ready {
        handle.shutdown().await;
        drop(engine);
        bail!(
            "Timed out waiting for Vela daemon control socket at {}",
            sock_path.display()
        );
    }

    let toggle_params = if opts.no_capture {
        json!({
            "enabled": false,
            "mitm": false,
            "takeover": false,
        })
    } else {
        json!({
            "enabled": true,
            "mitm": opts.mitm,
            "port": opts.capture_port,
            "takeover": false,
        })
    };
    if let Err(err) = send_ipc_request_to(&sock_path, "capture.toggle", toggle_params).await {
        handle.shutdown().await;
        drop(engine);
        bail!("Vela daemon failed to configure capture proxy: {err}");
    }

    let status = send_ipc_request_to(&sock_path, "status", json!({}))
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let ready_payload = json!({
        "ready": true,
        "pid": std::process::id(),
        "version": status["version"],
        "socket": sock_path.to_string_lossy(),
        "capture": status["capture"],
    });

    if opts.json_output {
        let mut line = serde_json::to_string(&ready_payload)?;
        line.push('\n');
        let stdout = std::io::stdout();
        let mut locked = stdout.lock();
        locked.write_all(line.as_bytes())?;
        locked.flush()?;
    } else {
        let cap_running = status["capture"]["running"].as_bool().unwrap_or(false);
        let cap_addr = status["capture"]["listen_addr"].as_str().unwrap_or("-");
        let cap_mitm = status["capture"]["mitm_enabled"].as_bool().unwrap_or(false);
        eprintln!(
            "Vela daemon v{} ready (pid={}, socket={}, capture={}, mitm={}) — press Ctrl-C to stop",
            status["version"]
                .as_str()
                .unwrap_or(env!("CARGO_PKG_VERSION")),
            std::process::id(),
            sock_path.display(),
            if cap_running { cap_addr } else { "off" },
            if cap_mitm { "on" } else { "off" },
        );
    }

    wait_for_shutdown_signal().await;

    if !opts.json_output {
        eprintln!("Vela daemon shutting down...");
    }
    handle.shutdown().await;
    for _ in 0..40 {
        if !sock_path.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    drop(engine);
    Ok(())
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = sigterm.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
