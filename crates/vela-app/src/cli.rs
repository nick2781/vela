//! AI-friendly CLI subcommands (`vela <status|route|capture|traffic> [--json]`).
//!
//! Talks to the running Vela desktop instance over its private Unix domain socket
//! (`vela-ctl.sock`) without initializing GPUI or spawning a second Mihomo core.
use anyhow::{Result, bail};
use clap::{Subcommand, ValueEnum};
use serde_json::{Value, json};
use vela_runtime::ipc::send_ipc_request;

#[derive(Subcommand)]
pub(crate) enum Command {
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
}

#[derive(Subcommand)]
pub(crate) enum RouteCmd {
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
pub(crate) enum TrafficCmd {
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
pub(crate) enum ModeArg {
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
pub(crate) enum ToggleArg {
    On,
    Off,
}

impl ToggleArg {
    fn as_bool(self) -> bool {
        matches!(self, Self::On)
    }
}

#[derive(Subcommand)]
pub(crate) enum CaptureCmd {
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
    /// List captured HTTP/HTTPS exchanges.
    List {
        #[arg(long)]
        host: Option<String>,
        #[arg(long)]
        method: Option<String>,
        #[arg(long)]
        status: Option<u16>,
        #[arg(long)]
        action: Option<String>,
        #[arg(long)]
        client_ip: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: u64,
    },
    /// Inspect full headers, body, and cURL command for a captured exchange ID.
    Show { id: u64 },
    /// Replay a captured HTTP/HTTPS exchange and return the new response.
    Replay { id: u64 },
    /// Clear captured exchanges.
    Clear,
    /// Export captured exchanges to HAR 1.2 (stdout if path omitted).
    Export { path: Option<String> },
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
pub(crate) enum MockCmd {
    List,
    Add {
        pattern: String,
        #[arg(long, default_value = r#"{"ok":true}"#)]
        body: String,
        #[arg(long, default_value_t = 200)]
        status: u16,
        #[arg(long, default_value = "application/json")]
        content_type: String,
    },
    Remove {
        target: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum MitmCmd {
    List,
    Add { host: String },
    Remove { host: String },
}

#[derive(Subcommand)]
pub(crate) enum PolicyCmd {
    List,
    Select { group: String, node: String },
    Test { name: Option<String> },
}

#[derive(Subcommand)]
pub(crate) enum RuleCmd {
    /// Preview which routing rule matches a domain or IP.
    Test { target: String },
    /// Add a quick Mihomo rule (e.g. "DOMAIN-SUFFIX,example.com,DIRECT") and reload.
    Add { rule: String },
}

#[derive(Subcommand)]
pub(crate) enum DnsCmd {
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

pub(crate) fn run(command: Command, json_output: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = rt.block_on(dispatch_cli(command));
    match result {
        Ok((op, data)) => {
            if json_output {
                println!("{}", serde_json::to_string_pretty(&data)?);
            } else {
                print_human(&op, &data);
            }
            Ok(())
        }
        Err(err) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &json!({ "ok": false, "error": err.to_string() })
                    )?
                );
            } else {
                eprintln!("vela: {err}");
            }
            bail!("{err}")
        }
    }
}

async fn dispatch_cli(command: Command) -> Result<(String, Value)> {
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
                limit,
            } => (
                "capture.list",
                json!({
                    "host": host,
                    "method": method,
                    "status": status,
                    "action": action,
                    "client_ip": client_ip,
                    "limit": limit,
                }),
            ),
            CaptureCmd::Show { id } => ("capture.show", json!({ "id": id })),
            CaptureCmd::Replay { id } => ("capture.replay", json!({ "id": id })),
            CaptureCmd::Clear => ("capture.clear", json!({})),
            CaptureCmd::Export { path } => ("capture.export_har", json!({ "path": path })),
            CaptureCmd::Mock { action } => match action {
                MockCmd::List => ("capture.mock.list", json!({})),
                MockCmd::Add {
                    pattern,
                    body,
                    status,
                    content_type,
                } => (
                    "capture.mock.add",
                    json!({
                        "pattern": pattern,
                        "body": body,
                        "status": status,
                        "content_type": content_type,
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
        },
    };
    let data = send_ipc_request(op, params).await?;
    Ok((op.to_owned(), data))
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
        "capture.list" => {
            if let Some(items) = data["items"].as_array() {
                if items.is_empty() {
                    println!("No captured exchanges.");
                    return;
                }
                println!(
                    "{:<5} {:<6} {:<7} {:<8} {:<8} URL",
                    "ID", "STATUS", "METHOD", "MODE", "TIME"
                );
                for item in items {
                    let status = item["status"]
                        .as_u64()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "-".into());
                    println!(
                        "{:<5} {:<6} {:<7} {:<8} {:<8} {}",
                        item["id"].as_u64().unwrap_or(0),
                        status,
                        item["method"].as_str().unwrap_or(""),
                        item["action"].as_str().unwrap_or(""),
                        format!("{}ms", item["elapsed_ms"].as_u64().unwrap_or(0)),
                        item["url"].as_str().unwrap_or(""),
                    );
                }
            }
        }
        "capture.show" => {
            let ex = &data["exchange"];
            println!(
                "#{} {} {} -> {} ({} ms) [{}]",
                ex["id"].as_u64().unwrap_or(0),
                ex["method"].as_str().unwrap_or(""),
                ex["url"].as_str().unwrap_or(""),
                ex["status"]
                    .as_u64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                ex["elapsed_ms"].as_u64().unwrap_or(0),
                ex["action"].as_str().unwrap_or(""),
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
            if let Some(body) = data["pretty_response_body"].as_str()
                && !body.is_empty()
            {
                println!("\n--- Response Body ---\n{body}");
            }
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
