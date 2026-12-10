//! AI-friendly CLI subcommands (`vela <status|route|capture|traffic|update> [--json]`).
//!
//! Talks to the running Vela desktop instance over its private Unix domain socket
//! (`vela-ctl.sock`) without initializing GPUI or spawning a second Mihomo core.
use anyhow::{Context as _, Result, bail};
use clap::{Subcommand, ValueEnum};
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::path::Path;
use vela_runtime::ipc::{
    agent_skill_markdown, cli_install_status, control_socket_path, install_agent_skill,
    send_ipc_request, send_ipc_stream,
};

const REPO_RELEASES_BASE: &str = "https://github.com/nick2781/vela/releases";

pub fn cli_version_label() -> &'static str {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(&p).ok().or(Some(p)))
        .is_some_and(|p| is_bundled_in_app(&p));
    if bundled {
        concat!(env!("CARGO_PKG_VERSION"), " (cli · Vela.app)")
    } else {
        concat!(env!("CARGO_PKG_VERSION"), " (cli · standalone)")
    }
}

#[derive(Subcommand)]
pub enum Command {
    /// Show Vela status, active mode, ports, throughput, and capture state.
    Status,
    /// Control routing mode, system proxy, TUN, policies, rules, DNS, and connectivity checks.
    Route {
        #[command(subcommand)]
        action: RouteCmd,
    },
    /// Control desktop & mobile HTTPS capture, inspect requests, replay, mock, and throttle.
    Capture {
        #[command(subcommand)]
        action: CaptureCmd,
    },
    /// Inspect live/closed connections and persistent traffic history.
    Traffic {
        #[command(subcommand)]
        action: TrafficCmd,
    },
    /// Diagnose Vela desktop, Mihomo kernel, System Proxy/TUN, Capture, Root CA, and CLI health.
    Doctor,
    /// Install or print the Vela AI Agent Skill (`SKILL.md`) for Claude Code, Codex, Cursor, and Antigravity.
    Skill {
        /// Install `SKILL.md` into detected AI coding agent skill directories.
        #[arg(long)]
        install: bool,
        /// Print the raw `SKILL.md` content to stdout.
        #[arg(long)]
        print: bool,
    },
    /// Check for updates or self-update the standalone `vela` CLI binary.
    Update {
        /// Only check if a newer release is available without modifying the binary.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
pub enum RouteCmd {
    /// Switch outbound routing mode (rule, global, direct).
    Mode {
        #[arg(value_enum)]
        mode: ModeArg,
    },
    /// Enable or disable macOS System Proxy.
    Proxy {
        #[arg(value_enum)]
        state: ToggleArg,
    },
    /// Enable or disable TUN Mode.
    Tun {
        #[arg(value_enum)]
        state: ToggleArg,
    },
    /// Inspect, switch, or benchmark routing policy groups and nodes.
    Policy {
        #[command(subcommand)]
        action: PolicyCmd,
    },
    /// Preview rule matching or add a quick routing rule.
    Rule {
        #[command(subcommand)]
        action: RuleCmd,
    },
    /// Run DNS queries, view live DNS query stream, or flush resolver caches.
    Dns {
        #[command(subcommand)]
        action: DnsCmd,
    },
    /// Run exit IP & service connectivity diagnostics (or probe a custom URL / policy).
    Check {
        /// Probe a specific URL via both Proxy and Direct routes.
        #[arg(long)]
        url: Option<String>,
        /// Run egress check through a specific policy group or node.
        #[arg(long)]
        proxy: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum TrafficCmd {
    /// Stream new live connections in real time (NDJSON when `--json` is set).
    Watch {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        process: Option<String>,
        #[arg(long)]
        policy: Option<String>,
        /// Emit currently active connections first before watching new ones.
        #[arg(long)]
        existing: bool,
        /// Stop automatically after emitting N events.
        #[arg(long)]
        count: Option<u64>,
    },
    /// List active or closed network connections.
    Requests {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        process: Option<String>,
        #[arg(long)]
        policy: Option<String>,
        /// Show recently closed connections instead of active ones.
        #[arg(long)]
        closed: bool,
        #[arg(long, default_value_t = 30)]
        limit: u64,
    },
    /// Show persistent traffic history summary.
    History {
        #[arg(long, default_value_t = 7)]
        days: u64,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ModeArg {
    Rule,
    Global,
    Direct,
}

impl ModeArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::Global => "global",
            Self::Direct => "direct",
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ToggleArg {
    On,
    Off,
}

impl ToggleArg {
    fn as_bool(self) -> bool {
        matches!(self, Self::On)
    }
}

#[derive(Subcommand)]
pub enum CaptureCmd {
    /// Start the HTTPS capture proxy.
    On {
        /// Optional listening port (default 9098).
        #[arg(long)]
        port: Option<u16>,
        /// Also route this Mac's System Proxy through the capture port.
        #[arg(long)]
        takeover: bool,
    },
    /// Stop the HTTPS capture proxy.
    Off,
    /// Stream captured HTTP/HTTPS/SSE/WebSocket exchanges in real time (NDJSON with `--json`).
    Watch {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        method: Option<String>,
        /// Exact status code (e.g. `500`) or status class (`2xx`, `4xx`, `5xx`).
        #[arg(long)]
        status: Option<String>,
        /// Filter by client app/process name or IP.
        #[arg(long)]
        process: Option<String>,
        /// Only emit SSE or WebSocket streaming exchanges.
        #[arg(long)]
        stream: bool,
        /// Emit existing buffered exchanges first before watching new ones.
        #[arg(long)]
        existing: bool,
        /// Stop automatically after emitting N events.
        #[arg(long)]
        count: Option<u64>,
    },
    /// List captured HTTP/HTTPS/SSE/WebSocket exchanges.
    List {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        method: Option<String>,
        /// Exact status code (e.g. `500`) or status class (`2xx`, `4xx`, `5xx`).
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        client_ip: Option<String>,
        /// Filter by client app/process name or source label.
        #[arg(long)]
        process: Option<String>,
        /// Only list SSE / WebSocket streaming exchanges.
        #[arg(long)]
        stream: bool,
        #[arg(long, default_value_t = 30)]
        limit: u64,
    },
    /// Wait for the next captured request matching filters and return its full details (ideal for CI & AI agents).
    Wait {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        method: Option<String>,
        /// Exact status code (e.g. `500`) or status class (`2xx`, `4xx`, `5xx`).
        #[arg(long)]
        status: Option<String>,
        /// Maximum seconds to wait before timing out (default 30).
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// Inspect full headers, body, cURL command, and SSE/WS frames for a captured exchange ID.
    Show { id: u64 },
    /// Export a redacted incident diagnostic bundle (Markdown + matched rule + DNS) for a capture ID.
    Bundle { id: u64 },
    /// Replay a captured HTTP/HTTPS exchange and return the new response.
    Replay { id: u64 },
    /// Send a custom composed HTTP/HTTPS request through Vela and record the response.
    Compose {
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        #[arg(long)]
        url: String,
        /// Request header in `Name: Value` format (repeatable).
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        #[arg(short = 'd', long, default_value = "")]
        body: String,
    },
    /// Diff two captured exchanges (summary, headers, and JSON/line body changes).
    Diff { left_id: u64, right_id: u64 },
    /// Manage interactive request/response breakpoints.
    Breakpoint {
        #[command(subcommand)]
        action: BreakpointCmd,
    },
    /// Detect booted iOS Simulators and install Vela Root CA with one command.
    Simulator {
        #[command(subcommand)]
        action: SimulatorCmd,
    },
    /// Clear captured exchanges.
    Clear,
    /// Export captured exchanges to HAR 1.2 (stdout if path omitted).
    Export { path: Option<String> },
    /// Import a HAR 1.2 file into Vela Capture for inspection & diffing.
    Import { path: String },
    /// Manage Map Local mock response rules.
    Mock {
        #[command(subcommand)]
        action: MockCmd,
    },
    /// Manage HTTPS MITM decryption domain allowlist.
    Mitm {
        #[command(subcommand)]
        action: MitmCmd,
    },
    /// Set weak network simulation preset (off, 4g, 3g, lossy).
    Throttle {
        preset: String,
        #[arg(long)]
        target_ip: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum BreakpointCmd {
    /// List configured breakpoint rules and currently paused requests.
    List,
    /// Add a breakpoint rule (pauses matching requests/responses).
    Add {
        pattern: String,
        #[arg(short = 'X', long)]
        method: Option<String>,
        /// Pause before sending request upstream (default true).
        #[arg(long, default_value_t = true)]
        request: bool,
        /// Pause before returning response to client.
        #[arg(long, default_value_t = false)]
        response: bool,
    },
    /// Remove a breakpoint rule by ID or pattern.
    Remove { target: String },
    /// List currently paused breakpoint interceptions.
    Pending,
    /// Resume a paused breakpoint (optionally modifying body/status/url).
    Resume {
        id: u64,
        #[arg(long)]
        status: Option<u16>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    /// Abort a paused breakpoint (returns 502 to client).
    Abort { id: u64 },
}

#[derive(Subcommand)]
pub enum SimulatorCmd {
    /// List currently booted Xcode iOS Simulators.
    List,
    /// Install Vela Root CA into booted iOS Simulators (or a specific UDID).
    InstallCa {
        #[arg(long)]
        udid: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum MockCmd {
    List,
    Add {
        pattern: String,
        #[arg(long, default_value = r#"{"ok":true}"#)]
        body: String,
        #[arg(long, default_value_t = 200)]
        status: u16,
        #[arg(long, default_value = "application/json")]
        content_type: String,
        #[arg(long, default_value = "Default")]
        group: String,
    },
    Remove {
        target: String,
    },
}

#[derive(Subcommand)]
pub enum MitmCmd {
    List,
    Add { host: String },
    Remove { host: String },
}

#[derive(Subcommand)]
pub enum PolicyCmd {
    List,
    Select { group: String, node: String },
    Test { name: Option<String> },
}

#[derive(Subcommand)]
pub enum RuleCmd {
    /// Preview which routing rule matches a domain or IP.
    Test { target: String },
    /// Add a quick Mihomo rule (e.g. "DOMAIN-SUFFIX,example.com,DIRECT") and reload.
    Add { rule: String },
}

#[derive(Subcommand)]
pub enum DnsCmd {
    Query {
        name: String,
        #[arg(long, default_value = "A")]
        record_type: String,
    },
    Flush,
    Stream {
        #[arg(long, default_value_t = 30)]
        limit: u64,
    },
}

pub fn run(command: Command, json_output: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    match command {
        Command::Capture {
            action:
                CaptureCmd::Watch {
                    host,
                    method,
                    status,
                    process,
                    stream,
                    existing,
                    count,
                },
        } => {
            let params = json!({
                "host": host,
                "method": method,
                "status": status,
                "process": process,
                "stream": stream,
                "existing": existing,
                "count": count,
            });
            rt.block_on(send_ipc_stream("capture.watch", params, |item| {
                if json_output {
                    if let Ok(line) = serde_json::to_string(&item) {
                        println!("{line}");
                    }
                } else {
                    print_capture_watch_line(&item);
                }
                true
            }))
            .map_err(|err| report_cli_error(err.into(), json_output))
        }
        Command::Traffic {
            action:
                TrafficCmd::Watch {
                    host,
                    process,
                    policy,
                    existing,
                    count,
                },
        } => {
            let params = json!({
                "host": host,
                "process": process,
                "policy": policy,
                "existing": existing,
                "count": count,
            });
            rt.block_on(send_ipc_stream("traffic.watch", params, |item| {
                if json_output {
                    if let Ok(line) = serde_json::to_string(&item) {
                        println!("{line}");
                    }
                } else {
                    println!(
                        "{:<7} {:<16} {:<16} {}:{}",
                        item["protocol"].as_str().unwrap_or(""),
                        item["process"].as_str().unwrap_or("-"),
                        item["policy"].as_str().unwrap_or(""),
                        item["host"].as_str().unwrap_or(""),
                        item["port"].as_u64().unwrap_or(0),
                    );
                }
                true
            }))
            .map_err(|err| report_cli_error(err.into(), json_output))
        }
        other => {
            let result = rt.block_on(dispatch_cli(other));
            match result {
                Ok((op, data)) => {
                    if (op == "skill.print" || op == "capture.bundle") && !json_output {
                        if let Some(md) = data["markdown"].as_str() {
                            print!("{md}");
                        }
                    } else if json_output {
                        println!("{}", serde_json::to_string_pretty(&data)?);
                    } else {
                        print_human(&op, &data);
                    }
                    Ok(())
                }
                Err(err) => Err(report_cli_error(err, json_output)),
            }
        }
    }
}

fn report_cli_error(err: anyhow::Error, json_output: bool) -> anyhow::Error {
    if json_output {
        if let Ok(encoded) =
            serde_json::to_string_pretty(&json!({ "ok": false, "error": err.to_string() }))
        {
            println!("{encoded}");
        }
    } else {
        eprintln!("vela: {err}");
    }
    err
}

fn print_capture_watch_line(item: &Value) {
    let status = item["status"]
        .as_u64()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "-".into());
    let stream_tag = match item["stream_kind"].as_str().unwrap_or("none") {
        "sse" => " [SSE]",
        "web_socket" => " [WS]",
        _ => "",
    };
    println!(
        "#{} {:<4} {:<6} {:<14} {:<7} {:>6}ms {}{}",
        item["id"].as_u64().unwrap_or(0),
        status,
        item["method"].as_str().unwrap_or(""),
        item["source"].as_str().unwrap_or(""),
        item["action"].as_str().unwrap_or(""),
        item["elapsed_ms"].as_u64().unwrap_or(0),
        item["url"].as_str().unwrap_or(""),
        stream_tag,
    );
}

async fn dispatch_cli(command: Command) -> Result<(String, Value)> {
    match command {
        Command::Update { check } => {
            let data = run_self_update(check).await?;
            return Ok(("update".to_owned(), data));
        }
        Command::Skill { install, print } => {
            if install {
                let paths = install_agent_skill()?;
                return Ok((
                    "skill.install".to_owned(),
                    json!({ "installed": true, "paths": paths }),
                ));
            }
            if print || !install {
                return Ok((
                    "skill.print".to_owned(),
                    json!({ "markdown": agent_skill_markdown() }),
                ));
            }
        }
        Command::Doctor => {
            let data = run_doctor().await;
            return Ok(("doctor".to_owned(), data));
        }
        _ => {}
    }

    let (op, params) = match command {
        Command::Status => ("status", json!({})),
        Command::Route { action } => match action {
            RouteCmd::Mode { mode } => ("mode", json!({ "mode": mode.as_str() })),
            RouteCmd::Proxy { state } => ("proxy", json!({ "enabled": state.as_bool() })),
            RouteCmd::Tun { state } => ("tun", json!({ "enabled": state.as_bool() })),
            RouteCmd::Policy { action } => match action {
                PolicyCmd::List => ("policy.list", json!({})),
                PolicyCmd::Select { group, node } => {
                    ("policy.select", json!({ "group": group, "node": node }))
                }
                PolicyCmd::Test { name } => ("policy.test", json!({ "name": name })),
            },
            RouteCmd::Rule { action } => match action {
                RuleCmd::Test { target } => ("rule.test", json!({ "target": target })),
                RuleCmd::Add { rule } => ("rule.add", json!({ "rule": rule })),
            },
            RouteCmd::Dns { action } => match action {
                DnsCmd::Query { name, record_type } => {
                    ("dns.query", json!({ "name": name, "type": record_type }))
                }
                DnsCmd::Flush => ("dns.flush", json!({})),
                DnsCmd::Stream { limit } => ("dns.stream", json!({ "limit": limit })),
            },
            RouteCmd::Check { url, proxy } => ("check", json!({ "url": url, "proxy": proxy })),
        },
        Command::Capture { action } => match action {
            CaptureCmd::On { port, takeover } => (
                "capture.toggle",
                json!({ "enabled": true, "port": port, "takeover": takeover }),
            ),
            CaptureCmd::Off => ("capture.toggle", json!({ "enabled": false })),
            CaptureCmd::List {
                host,
                method,
                status,
                action,
                client_ip,
                process,
                stream,
                limit,
            } => (
                "capture.list",
                json!({
                    "host": host,
                    "method": method,
                    "status": status,
                    "action": action,
                    "client_ip": client_ip,
                    "process": process,
                    "stream": stream,
                    "limit": limit,
                }),
            ),
            CaptureCmd::Wait {
                host,
                path,
                method,
                status,
                timeout,
            } => (
                "capture.wait",
                json!({
                    "host": host,
                    "path": path,
                    "method": method,
                    "status": status,
                    "timeout": timeout,
                }),
            ),
            CaptureCmd::Show { id } => ("capture.show", json!({ "id": id })),
            CaptureCmd::Bundle { id } => ("capture.bundle", json!({ "id": id })),
            CaptureCmd::Replay { id } => ("capture.replay", json!({ "id": id })),
            CaptureCmd::Compose {
                method,
                url,
                headers,
                body,
            } => (
                "capture.compose",
                json!({
                    "method": method,
                    "url": url,
                    "headers": headers,
                    "body": body,
                }),
            ),
            CaptureCmd::Diff { left_id, right_id } => (
                "capture.diff",
                json!({ "left_id": left_id, "right_id": right_id }),
            ),
            CaptureCmd::Breakpoint { action } => match action {
                BreakpointCmd::List => ("capture.breakpoint.list", json!({})),
                BreakpointCmd::Add {
                    pattern,
                    method,
                    request,
                    response,
                } => (
                    "capture.breakpoint.add",
                    json!({
                        "pattern": pattern,
                        "method": method,
                        "request": request,
                        "response": response,
                    }),
                ),
                BreakpointCmd::Remove { target } => {
                    ("capture.breakpoint.remove", json!({ "target": target }))
                }
                BreakpointCmd::Pending => ("capture.breakpoint.pending", json!({})),
                BreakpointCmd::Resume {
                    id,
                    status,
                    url,
                    body,
                } => (
                    "capture.breakpoint.resume",
                    json!({
                        "id": id,
                        "status": status,
                        "url": url,
                        "body": body,
                    }),
                ),
                BreakpointCmd::Abort { id } => ("capture.breakpoint.abort", json!({ "id": id })),
            },
            CaptureCmd::Simulator { action } => match action {
                SimulatorCmd::List => ("capture.simulator.list", json!({})),
                SimulatorCmd::InstallCa { udid } => {
                    ("capture.simulator.install_ca", json!({ "udid": udid }))
                }
            },
            CaptureCmd::Watch { .. } => unreachable!(),
            CaptureCmd::Clear => ("capture.clear", json!({})),
            CaptureCmd::Export { path } => ("capture.export_har", json!({ "path": path })),
            CaptureCmd::Import { path } => ("capture.import_har", json!({ "path": path })),
            CaptureCmd::Mock { action } => match action {
                MockCmd::List => ("capture.mock.list", json!({})),
                MockCmd::Add {
                    pattern,
                    body,
                    status,
                    content_type,
                    group,
                } => (
                    "capture.mock.add",
                    json!({
                        "pattern": pattern,
                        "body": body,
                        "status": status,
                        "content_type": content_type,
                        "group": group,
                    }),
                ),
                MockCmd::Remove { target } => ("capture.mock.remove", json!({ "target": target })),
            },
            CaptureCmd::Mitm { action } => match action {
                MitmCmd::List => ("capture.mitm.list", json!({})),
                MitmCmd::Add { host } => ("capture.mitm.add", json!({ "host": host })),
                MitmCmd::Remove { host } => ("capture.mitm.remove", json!({ "host": host })),
            },
            CaptureCmd::Throttle { preset, target_ip } => (
                "capture.throttle",
                json!({ "preset": preset, "target_ip": target_ip }),
            ),
        },
        Command::Traffic { action } => match action {
            TrafficCmd::Requests {
                host,
                process,
                policy,
                closed,
                limit,
            } => (
                "requests.list",
                json!({
                    "host": host,
                    "process": process,
                    "policy": policy,
                    "closed": closed,
                    "limit": limit,
                }),
            ),
            TrafficCmd::History { days } => ("history", json!({ "days": days })),
            TrafficCmd::Watch { .. } => unreachable!(),
        },
        Command::Update { .. } | Command::Doctor | Command::Skill { .. } => unreachable!(),
    };
    let data = send_ipc_request(op, params).await?;
    Ok((op.to_owned(), data))
}

async fn run_doctor() -> Value {
    match send_ipc_request("doctor", json!({})).await {
        Ok(data) => data,
        Err(err) => {
            let sock = control_socket_path()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "unknown".into());
            let cli_path = cli_install_status();
            json!({
                "healthy": false,
                "checks": [
                    {
                        "name": "desktop_ipc",
                        "status": "fail",
                        "detail": format!("Vela desktop is not running ({sock}): {err}"),
                        "hint": "Launch Vela.app (or run `open -a Vela`) first."
                    },
                    {
                        "name": "cli_path",
                        "status": if cli_path.is_some() { "ok" } else { "warn" },
                        "detail": cli_path.as_ref().map_or_else(|| "Not linked in /usr/local/bin or ~/.local/bin".into(), |p| p.display().to_string()),
                        "hint": if cli_path.is_some() { Value::Null } else { json!("Install from Vela → Settings → Command-Line Tool.") }
                    }
                ]
            })
        }
    }
}

fn parse_tag_from_release_url(url: &str) -> Option<String> {
    let base = url.split(['?', '#']).next()?.trim_end_matches('/');
    let (_, tag) = base.rsplit_once("/releases/tag/")?;
    let tag = tag.trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_owned())
    }
}

fn cli_asset_name(version: &str) -> Result<String> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let suffix = "macos-arm64";
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    let suffix = "macos-x64";
    #[cfg(not(all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    )))]
    let suffix: &str = bail!("Self-update is currently supported on macOS (arm64 / x64).");

    Ok(format!("vela-cli-{version}-{suffix}"))
}

fn parse_sha256_file(contents: &str, expected_filename: &str) -> Option<String> {
    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let filename = parts.next().map(|f| f.trim_start_matches('*'));
        let matches = hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && (filename.is_none() || filename == Some(expected_filename));
        if matches {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn is_bundled_in_app(exe: &Path) -> bool {
    exe.to_string_lossy().contains(".app/Contents/MacOS")
}

async fn run_self_update(check_only: bool) -> Result<Value> {
    let current_str = env!("CARGO_PKG_VERSION");
    let current_ver = Version::parse(current_str)?;
    let exe_path = std::env::current_exe().context("resolve current executable path")?;
    let canonical_exe = std::fs::canonicalize(&exe_path).unwrap_or_else(|_| exe_path.clone());
    let bundled = is_bundled_in_app(&canonical_exe);

    let no_redirect = reqwest::Client::builder()
        .user_agent(format!("vela-cli/{current_str}"))
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let client = reqwest::Client::builder()
        .user_agent(format!("vela-cli/{current_str}"))
        .timeout(std::time::Duration::from_secs(60))
        .build()?;

    let latest_url = format!("{REPO_RELEASES_BASE}/latest");
    let latest_resp = no_redirect
        .head(&latest_url)
        .send()
        .await
        .context("check latest GitHub release")?;
    let location = latest_resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .context("GitHub latest release did not return a redirect location")?;
    let tag_name = parse_tag_from_release_url(location)
        .with_context(|| format!("could not parse release tag from `{location}`"))?;
    let release_url = format!("{REPO_RELEASES_BASE}/tag/{tag_name}");

    let latest_str = tag_name.trim_start_matches('v').to_owned();
    let latest_ver = Version::parse(&latest_str)
        .with_context(|| format!("invalid release version: {tag_name}"))?;
    let update_available = latest_ver > current_ver;
    let asset_name = cli_asset_name(&latest_str)?;
    let sha_name = format!("{asset_name}.sha256");
    let binary_url = format!("{REPO_RELEASES_BASE}/download/{tag_name}/{asset_name}");
    let sha_url = format!("{REPO_RELEASES_BASE}/download/{tag_name}/{sha_name}");

    if check_only || !update_available {
        let asset_available = no_redirect
            .head(&binary_url)
            .send()
            .await
            .map(|r| r.status().is_success() || r.status().is_redirection())
            .unwrap_or(false);
        return Ok(json!({
            "current": current_str,
            "latest": latest_str,
            "update_available": update_available,
            "updated": false,
            "bundled_in_app": bundled,
            "executable": canonical_exe,
            "release_url": release_url,
            "asset": asset_name,
            "asset_available": asset_available,
        }));
    }

    if bundled {
        return Ok(json!({
            "current": current_str,
            "latest": latest_str,
            "update_available": true,
            "updated": false,
            "bundled_in_app": true,
            "executable": canonical_exe,
            "release_url": release_url,
            "message": "This `vela` CLI is linked to Vela.app. Update via Vela → Check for Updates, or download the standalone CLI binary.",
        }));
    }

    let expected_sha_raw = client
        .get(&sha_url)
        .send()
        .await
        .context("download CLI checksum")?
        .error_for_status()
        .with_context(|| format!("release {tag_name} is missing checksum `{sha_name}`"))?
        .text()
        .await?;
    let expected_sha = parse_sha256_file(&expected_sha_raw, &asset_name)
        .context("invalid SHA-256 checksum file")?;

    let binary_bytes = client
        .get(&binary_url)
        .send()
        .await
        .context("download CLI binary")?
        .error_for_status()
        .with_context(|| {
            format!("release {tag_name} does not contain standalone CLI binary `{asset_name}`")
        })?
        .bytes()
        .await?;

    let actual_sha = format!("{:x}", Sha256::digest(&binary_bytes));
    if actual_sha != expected_sha {
        bail!("SHA-256 mismatch for {asset_name}: expected {expected_sha}, got {actual_sha}");
    }

    replace_executable_bytes(&canonical_exe, &binary_bytes)?;

    Ok(json!({
        "current": current_str,
        "latest": latest_str,
        "update_available": true,
        "updated": true,
        "bundled_in_app": false,
        "executable": canonical_exe,
        "sha256": actual_sha,
        "release_url": release_url,
    }))
}

fn replace_executable_bytes(target: &Path, binary_bytes: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .context("resolve parent directory of current executable")?;
    let staged = parent.join(format!(".vela-update-{}", std::process::id()));
    std::fs::write(&staged, binary_bytes).with_context(|| {
        format!(
            "cannot write updated binary into {} (check write permissions)",
            parent.display()
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Err(err) = std::fs::rename(&staged, target) {
        let _ = std::fs::remove_file(&staged);
        return Err(err).with_context(|| format!("replace {}", target.display()));
    }
    Ok(())
}

fn print_human(op: &str, data: &Value) {
    match op {
        "status" => {
            println!(
                "Vela v{}  connected={}  mock={}  mode={}  sysproxy={}  tun={}  port={}",
                data["version"].as_str().unwrap_or("?"),
                data["connected"].as_bool().unwrap_or(false),
                data["mock"].as_bool().unwrap_or(false),
                data["mode"].as_str().unwrap_or("-"),
                data["system_proxy"].as_bool().unwrap_or(false),
                data["tun"].as_bool().unwrap_or(false),
                data["mixed_port"].as_u64().unwrap_or(0),
            );
            println!(
                "Capture: running={}  mitm={}  addr={}  buffered={}",
                data["capture"]["running"].as_bool().unwrap_or(false),
                data["capture"]["mitm_enabled"].as_bool().unwrap_or(false),
                data["capture"]["lan_addr"]
                    .as_str()
                    .or_else(|| data["capture"]["listen_addr"].as_str())
                    .unwrap_or("-"),
                data["capture"]["buffered"].as_u64().unwrap_or(0),
            );
        }
        "update" => {
            let current = data["current"].as_str().unwrap_or("?");
            let latest = data["latest"].as_str().unwrap_or("?");
            if data["updated"].as_bool().unwrap_or(false) {
                println!(
                    "Updated vela CLI: v{current} -> v{latest} ({})",
                    data["executable"].as_str().unwrap_or("")
                );
            } else if let Some(msg) = data["message"].as_str() {
                println!("Update available: v{current} -> v{latest}\n{msg}");
            } else if data["update_available"].as_bool().unwrap_or(false) {
                println!(
                    "Update available: v{current} -> v{latest} ({})",
                    data["release_url"].as_str().unwrap_or("")
                );
            } else {
                println!("vela CLI v{current} is up to date.");
            }
        }
        "doctor" => {
            if let Some(checks) = data["checks"].as_array() {
                for check in checks {
                    let badge = match check["status"].as_str().unwrap_or("") {
                        "ok" => "[OK]  ",
                        "warn" => "[WARN]",
                        _ => "[FAIL]",
                    };
                    println!(
                        "{badge} {:<16} {}",
                        check["name"].as_str().unwrap_or(""),
                        check["detail"].as_str().unwrap_or("")
                    );
                    if let Some(hint) = check["hint"].as_str() {
                        println!("       -> {hint}");
                    }
                }
            }
        }
        "skill.install" => {
            if let Some(paths) = data["paths"].as_array() {
                println!("Installed Vela AI Agent Skill:");
                for p in paths {
                    println!("  - {}", p.as_str().unwrap_or(""));
                }
            }
        }
        "capture.list" => {
            if let Some(items) = data["items"].as_array() {
                if items.is_empty() {
                    println!("No captured exchanges.");
                    return;
                }
                println!(
                    "{:<5} {:<6} {:<7} {:<14} {:<8} {:<8} URL",
                    "ID", "STATUS", "METHOD", "SOURCE", "MODE", "TIME"
                );
                for item in items {
                    let status = item["status"]
                        .as_u64()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "-".into());
                    let stream_suffix = match item["stream_kind"].as_str().unwrap_or("none") {
                        "sse" => " [SSE]",
                        "web_socket" => " [WS]",
                        _ => "",
                    };
                    let gql_suffix = item["graphql_operation"]
                        .as_str()
                        .map(|op| format!(" [GQL {op}]"))
                        .unwrap_or_default();
                    println!(
                        "{:<5} {:<6} {:<7} {:<14} {:<8} {:<8} {}{}{}",
                        item["id"].as_u64().unwrap_or(0),
                        status,
                        item["method"].as_str().unwrap_or(""),
                        item["source"].as_str().unwrap_or(""),
                        item["action"].as_str().unwrap_or(""),
                        format!("{}ms", item["elapsed_ms"].as_u64().unwrap_or(0)),
                        item["url"].as_str().unwrap_or(""),
                        gql_suffix,
                        stream_suffix,
                    );
                }
            }
        }
        "capture.show" | "capture.wait" => {
            let ex = &data["exchange"];
            println!(
                "#{} {} {} -> {} ({} ms) [{}] ({})",
                ex["id"].as_u64().unwrap_or(0),
                ex["method"].as_str().unwrap_or(""),
                ex["url"].as_str().unwrap_or(""),
                ex["status"]
                    .as_u64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                ex["elapsed_ms"].as_u64().unwrap_or(0),
                ex["action"].as_str().unwrap_or(""),
                ex["client_process"]
                    .as_str()
                    .or_else(|| ex["client_ip"].as_str())
                    .unwrap_or(""),
            );
            if let Some(headers) = ex["request_headers"].as_array()
                && !headers.is_empty()
            {
                println!("\n--- Request Headers ---");
                for h in headers {
                    println!(
                        "{}: {}",
                        h["name"].as_str().unwrap_or(""),
                        h["value"].as_str().unwrap_or("")
                    );
                }
            }
            if let Some(headers) = ex["response_headers"].as_array()
                && !headers.is_empty()
            {
                println!("\n--- Response Headers ---");
                for h in headers {
                    println!(
                        "{}: {}",
                        h["name"].as_str().unwrap_or(""),
                        h["value"].as_str().unwrap_or("")
                    );
                }
            }
            if let Some(frames) = ex["frames"].as_array()
                && !frames.is_empty()
            {
                println!("\n--- Stream Frames ({}) ---", frames.len());
                for f in frames {
                    let dir = match f["direction"].as_str().unwrap_or("") {
                        "outbound" => "↑",
                        "inbound" => "↓",
                        _ => "⚡",
                    };
                    let ev = f["event_type"]
                        .as_str()
                        .or_else(|| f["opcode"].as_str())
                        .unwrap_or("");
                    println!(
                        "#{} +{}ms {dir} [{ev}] {}",
                        f["seq"].as_u64().unwrap_or(0),
                        f["offset_ms"].as_u64().unwrap_or(0),
                        f["payload"].as_str().unwrap_or(""),
                    );
                }
            }
            if let Some(body) = data["pretty_response_body"].as_str()
                && !body.is_empty()
            {
                println!("\n--- Response Body ---\n{body}");
            }
        }
        "capture.compose" => {
            let ex = &data["exchange"];
            println!(
                "Composed #{} {} {} -> {} ({} ms)",
                ex["id"].as_u64().unwrap_or(0),
                ex["method"].as_str().unwrap_or(""),
                ex["url"].as_str().unwrap_or(""),
                ex["status"]
                    .as_u64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                ex["elapsed_ms"].as_u64().unwrap_or(0),
            );
        }
        "capture.diff" => {
            let diff = &data["diff"];
            println!(
                "Diff: {}  vs  {}  ({} change(s))",
                diff["left_label"].as_str().unwrap_or(""),
                diff["right_label"].as_str().unwrap_or(""),
                data["total_changes"].as_u64().unwrap_or(0),
            );
            for (title, key) in [
                ("Summary", "summary"),
                ("Request Headers", "request_headers"),
                ("Response Headers", "response_headers"),
                ("Request Body", "request_body"),
                ("Response Body", "response_body"),
            ] {
                if let Some(rows) = diff[key].as_array() {
                    let changed: Vec<_> = rows
                        .iter()
                        .filter(|r| r["kind"].as_str() != Some("same"))
                        .collect();
                    if changed.is_empty() {
                        continue;
                    }
                    println!("\n--- {title} ---");
                    for row in changed {
                        let k = row["key"].as_str().unwrap_or("");
                        match row["kind"].as_str().unwrap_or("") {
                            "added" => println!("+ {k}: {}", row["right"].as_str().unwrap_or("")),
                            "removed" => println!("- {k}: {}", row["left"].as_str().unwrap_or("")),
                            _ => println!(
                                "~ {k}: {}  ->  {}",
                                row["left"].as_str().unwrap_or(""),
                                row["right"].as_str().unwrap_or("")
                            ),
                        }
                    }
                }
            }
        }
        "capture.simulator.list" => {
            if let Some(devs) = data["devices"].as_array() {
                if devs.is_empty() {
                    println!("No booted iOS Simulator found.");
                } else {
                    for d in devs {
                        println!(
                            "{} ({}) [{}]",
                            d["name"].as_str().unwrap_or(""),
                            d["runtime"].as_str().unwrap_or(""),
                            d["udid"].as_str().unwrap_or(""),
                        );
                    }
                }
            }
        }
        "capture.simulator.install_ca" => {
            println!("{}", data["message"].as_str().unwrap_or("Installed."));
        }
        "requests.list" => {
            if let Some(items) = data["items"].as_array() {
                if items.is_empty() {
                    println!("No matching connections.");
                    return;
                }
                println!("{:<8} {:<16} {:<16} HOST", "PROTO", "PROCESS", "POLICY");
                for item in items {
                    println!(
                        "{:<8} {:<16} {:<16} {}:{}",
                        item["protocol"].as_str().unwrap_or(""),
                        item["process"].as_str().unwrap_or("-"),
                        item["policy"].as_str().unwrap_or(""),
                        item["host"].as_str().unwrap_or(""),
                        item["port"].as_u64().unwrap_or(0),
                    );
                }
            }
        }
        _ => {
            if let Ok(pretty) = serde_json::to_string_pretty(data) {
                println!("{pretty}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_sha256_checksum_file() {
        let digest = "a".repeat(64);
        let content = format!("{digest}  vela-cli-0.8.0-macos-arm64\n");
        assert_eq!(
            parse_sha256_file(&content, "vela-cli-0.8.0-macos-arm64").as_deref(),
            Some(digest.as_str())
        );
        assert!(parse_sha256_file(&content, "other").is_none());
    }

    #[test]
    fn parses_release_tag_from_redirect_location() {
        assert_eq!(
            parse_tag_from_release_url("https://github.com/nick2781/vela/releases/tag/v0.8.0")
                .as_deref(),
            Some("v0.8.0")
        );
        assert_eq!(
            parse_tag_from_release_url(
                "https://github.com/nick2781/vela/releases/tag/v0.8.0/?foo=bar"
            )
            .as_deref(),
            Some("v0.8.0")
        );
        assert!(parse_tag_from_release_url("https://github.com/nick2781/vela/releases").is_none());
    }

    #[test]
    fn detects_app_bundled_executable_paths() {
        assert!(is_bundled_in_app(Path::new(
            "/Applications/Vela.app/Contents/MacOS/vela"
        )));
        assert!(!is_bundled_in_app(Path::new("/usr/local/bin/vela")));
    }
}
