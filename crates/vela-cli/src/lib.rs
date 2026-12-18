//! AI-friendly CLI subcommands (`vela <status|route|capture|traffic|rules|plugin|call|daemon|mcp|update> [--json]`).
//!
//! Talks to the running Vela desktop instance over its private Unix domain socket
//! (`vela-ctl.sock`) without initializing GPUI or spawning a second routing engine.
pub mod asserts;
pub mod daemon;
pub mod mcp;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand, ValueEnum};
use semver::Version;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use vela_runtime::ipc::{
    agent_skill_markdown, cli_install_status, control_socket_path, install_agent_skill,
    send_ipc_request, send_ipc_stream,
};
use vela_runtime::scaffold_external_plugin;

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

#[derive(Parser)]
#[command(
    name = "vela",
    bin_name = "vela",
    about = "Command-line interface for Vela network toolbox, traffic analyzer & HTTPS debugger"
)]
struct StandaloneCli {
    /// Output machine-readable JSON (for scripts & AI agents).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

/// Entrypoint shared by both the standalone `vela-cli` binary and the thin
/// `Vela.app/Contents/MacOS/vela-cli` launcher that links `libvela_desktop.dylib`.
pub fn run_standalone() -> Result<()> {
    let version = cli_version_label();
    let matches = StandaloneCli::command().version(version).get_matches();
    let cli = StandaloneCli::from_arg_matches(&matches)?;
    run(cli.command, cli.json)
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
    /// Manage declarative YAML Rule Packs for automated Request/Response Mock, Rewrite & JSON/Protobuf Patch.
    Rules {
        #[command(subcommand)]
        action: RulesPackCmd,
    },
    /// Manage Vela plugins, capability modules, and Protobuf / RPC schema registries.
    Plugin {
        #[command(subcommand)]
        action: PluginCmd,
    },
    /// Send HTTP or gRPC requests directly through Vela (recorded in Capture).
    Call {
        #[command(subcommand)]
        action: CallCmd,
    },
    /// Run Vela headlessly (IPC control plane, Capture Proxy, YAML Rules & Plugins) without a GUI window.
    Daemon {
        /// Listening port for the HTTP/HTTPS Capture Proxy (default 9098).
        #[arg(long)]
        capture_port: Option<u16>,
        /// Enable HTTPS MITM decryption on the Capture Proxy.
        #[arg(long)]
        mitm: bool,
        /// Start only the IPC control plane without starting the Capture Proxy.
        #[arg(long)]
        no_capture: bool,
        /// Optional custom Vela data directory (defaults to the standard app data directory).
        #[arg(long)]
        data_dir: Option<PathBuf>,
    },
    /// Diagnose Vela desktop, routing engine, System Proxy/TUN, Capture, Root CA, and CLI health.
    Doctor,
    /// Run Vela as a native stdio Model Context Protocol (MCP) server for AI coding agents.
    Mcp,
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

#[derive(Clone, Copy, ValueEnum, Default)]
pub enum ShowFormatArg {
    #[default]
    Summary,
    Curl,
    Fetch,
    Python,
    Raw,
    Decoded,
}

impl ShowFormatArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Curl => "curl",
            Self::Fetch => "fetch",
            Self::Python => "python",
            Self::Raw => "raw",
            Self::Decoded => "decoded",
        }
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
    /// Stream captured HTTP/HTTPS/gRPC/SSE/WebSocket exchanges in real time (NDJSON with `--json`).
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
        /// Unified filter bar query (e.g. `host:api.example.com status:5xx proto:grpc`).
        #[arg(long)]
        query: Option<String>,
        /// Treat `--query` as a raw regular expression.
        #[arg(long)]
        regex: bool,
        /// Filter by protocol tag (`grpc`, `protobuf`, `sse`, `ws`, `graphql`).
        #[arg(long)]
        protocol: Option<String>,
        /// Filter by matched YAML rule pack or rule ID.
        #[arg(long)]
        rule: Option<String>,
        /// Case-insensitive substring or `/regex/` matched against request/response/decoded bodies.
        #[arg(long)]
        body_query: Option<String>,
        /// Regular expression matched against request/response/decoded bodies.
        #[arg(long)]
        body_regex: Option<String>,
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
    /// List captured HTTP/HTTPS/gRPC/SSE/WebSocket exchanges.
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
        /// Unified filter bar query (e.g. `host:api.example.com status:5xx proto:grpc`).
        #[arg(long)]
        query: Option<String>,
        /// Treat `--query` as a raw regular expression.
        #[arg(long)]
        regex: bool,
        /// Filter by protocol tag (`grpc`, `protobuf`, `sse`, `ws`, `graphql`).
        #[arg(long)]
        protocol: Option<String>,
        /// Filter by matched YAML rule pack or rule ID.
        #[arg(long)]
        rule: Option<String>,
        /// Case-insensitive substring or `/regex/` matched against request/response/decoded bodies.
        #[arg(long)]
        body_query: Option<String>,
        /// Regular expression matched against request/response/decoded bodies.
        #[arg(long)]
        body_regex: Option<String>,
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
        /// Unified filter bar query (e.g. `host:api.example.com status:200 proto:grpc`).
        #[arg(long)]
        query: Option<String>,
        /// Treat `--query` as a raw regular expression.
        #[arg(long)]
        regex: bool,
        /// Filter by protocol tag (`grpc`, `protobuf`, `sse`, `ws`, `graphql`).
        #[arg(long)]
        protocol: Option<String>,
        /// Filter by matched YAML rule pack or rule ID.
        #[arg(long)]
        rule: Option<String>,
        /// Case-insensitive substring or `/regex/` matched against request/response/decoded bodies.
        #[arg(long)]
        body_query: Option<String>,
        /// Regular expression matched against request/response/decoded bodies.
        #[arg(long)]
        body_regex: Option<String>,
        /// Maximum seconds to wait before timing out (default 30).
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// Inspect full headers, body, cURL/Fetch/Python, raw HTTP, decoded Protobuf, or rewrite diff for a capture ID.
    Show {
        id: u64,
        /// Output format when printing human-readable output.
        #[arg(long, value_enum, default_value_t = ShowFormatArg::Summary)]
        format: ShowFormatArg,
        /// Include Original vs Rewritten diff when the exchange was mutated by rules.
        #[arg(long)]
        diff: bool,
    },
    /// Export a redacted incident diagnostic bundle (Markdown + matched rule + DNS) for a capture ID.
    Bundle { id: u64 },
    /// Replay a captured HTTP/HTTPS exchange and return the new response (with optional `--assert` checks).
    Replay {
        id: u64,
        /// Repeatable CI assertion: `status=200|2xx`, `max_ms=500`, `body.contains=text`, `header.<name>=<val>`, `json.<dot.path>=<expected>`.
        #[arg(long = "assert")]
        assertions: Vec<String>,
    },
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
    /// Export full Vela capture session archive (`.vela`, preserving frames, trailers & decoded bodies).
    ExportSession { path: String },
    /// Import a `.vela` capture session archive.
    ImportSession { path: String },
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
    /// Add a quick routing rule (e.g. "DOMAIN-SUFFIX,example.com,DIRECT") and reload.
    Add { rule: String },
}

#[derive(Subcommand)]
pub enum RulesPackCmd {
    /// List active YAML Rule Packs (persistent and ephemeral Agent packs).
    List,
    /// Print the raw YAML and metadata of a loaded Rule Pack.
    Show { name: String },
    /// Generate a starter YAML Rule Pack directly from a captured exchange ID.
    FromCapture { id: u64 },
    /// Validate syntax and regex matchers in a YAML Rule Pack file (or `-` for stdin).
    Validate {
        /// Path to the YAML rule pack file, or `-` to read from stdin.
        file: String,
    },
    /// Dry-run a YAML Rule Pack against a synthetic request/response.
    Test {
        /// Path to the YAML rule pack file, or `-` to read from stdin.
        file: String,
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        #[arg(long)]
        url: String,
        #[arg(long)]
        status: Option<u16>,
        #[arg(long, default_value = "")]
        body: String,
        #[arg(long, default_value = "")]
        response_body: String,
    },
    /// Apply a YAML Rule Pack (supports `-` for stdin and human `--ttl` like `15m`, `1h`, `300s`).
    Apply {
        /// Path to the YAML rule pack file, or `-` to read from stdin.
        file: String,
        /// Keep rule pack in memory only and auto-expire after `--ttl`.
        #[arg(long)]
        ephemeral: bool,
        /// Time-to-live for ephemeral packs (e.g., `15m`, `1h`, `300s`, or seconds like `900`).
        #[arg(long)]
        ttl: Option<String>,
    },
    /// Enable a loaded Rule Pack by name.
    Enable { name: String },
    /// Disable a loaded Rule Pack by name.
    Disable { name: String },
    /// Remove a Rule Pack by name.
    Remove { name: String },
    /// Immediately clear all temporary Agent ephemeral Rule Packs.
    ClearEphemeral,
    /// Reload persistent YAML Rule Packs from disk.
    Reload,
}

#[derive(Subcommand)]
pub enum PluginCmd {
    /// List all built-in capability modules, protocol decoders, and external JSON-RPC plugins.
    List,
    /// Inspect full details of a plugin (hooks, path, health, and Protobuf schemas).
    Inspect { id: String },
    /// Scaffold a new runnable external JSON-RPC plugin (`python`, `node`, `go`, `rust`, or `shell`).
    New {
        /// Plugin slug name (e.g. `my-decoder`).
        name: String,
        /// Language template: `python`, `node`, `go`, `rust`, or `shell`.
        #[arg(long, default_value = "python")]
        lang: String,
        /// Parent directory where the plugin folder will be created (defaults to current dir).
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Immediately install the scaffolded plugin into the running Vela instance.
        #[arg(long)]
        install: bool,
        /// Use a symlink instead of copying when paired with `--install`.
        #[arg(long)]
        link: bool,
    },
    /// Install an external JSON-RPC plugin folder (must contain `plugin.toml`).
    Install {
        /// Path to the plugin directory.
        path: PathBuf,
        /// Symlink the directory for live development instead of copying.
        #[arg(long)]
        link: bool,
    },
    /// Remove an installed external plugin by ID (e.g. `ext.my-decoder`).
    Remove { id: String },
    /// Run a live JSON-RPC smoke test against an external plugin.
    Test {
        /// Plugin ID (e.g. `ext.my-decoder`).
        id: String,
        /// Hook method to invoke (`decode_payload`, `rewrite_request`, or `rewrite_response`).
        #[arg(long, default_value = "decode_payload")]
        method: String,
        /// Optional JSON object string (or `@path/to/params.json`) passed as RPC params.
        #[arg(long)]
        input: Option<String>,
    },
    /// Enable an external plugin by ID (e.g., `ext.my-decoder`). Built-in plugins are always active.
    Enable { id: String },
    /// Disable an external plugin by ID (e.g., `ext.my-decoder`). Built-in plugins cannot be disabled.
    Disable { id: String },
    /// Reload all plugins, external manifests, and Protobuf schemas from disk.
    Reload,
    /// Configure Protobuf / RPC schema registry (`protobuf.yaml`).
    Protobuf {
        #[command(subcommand)]
        action: ProtobufCmd,
    },
}

#[derive(Subcommand)]
pub enum ProtobufCmd {
    /// Show loaded `.proto` directories, services, message types, and endpoint mappings.
    Status,
    /// Apply and compile a `protobuf.yaml` configuration file (or `-` for stdin).
    Apply { file: String },
    /// Add a `.proto` source include directory and recompile.
    AddDir { dir: PathBuf },
    /// Remove a `.proto` source include directory and recompile.
    RemoveDir { dir: PathBuf },
    /// Add or update an HTTP/gRPC endpoint → Protobuf message type mapping.
    AddMapping {
        /// Unique mapping ID.
        #[arg(long)]
        id: Option<String>,
        /// URL glob or `/regex/` pattern.
        #[arg(long)]
        url: String,
        /// Optional HTTP method filter (e.g., `POST`).
        #[arg(long)]
        method: Option<String>,
        /// Fully qualified request Protobuf message type.
        #[arg(long)]
        req: Option<String>,
        /// Fully qualified response Protobuf message type.
        #[arg(long)]
        res: Option<String>,
    },
    /// Remove an endpoint mapping by ID.
    RemoveMapping { id: String },
    /// Decode a binary Protobuf/gRPC payload file, `-` (stdin), or base64 string using loaded schemas.
    Decode {
        /// Fully qualified Protobuf message type (omit for schema-less wire decode).
        #[arg(long = "type")]
        message_type: Option<String>,
        /// File path, `-` for stdin, or raw base64 string.
        input: String,
    },
}

#[derive(Subcommand)]
pub enum CallCmd {
    /// Send an HTTP/HTTPS request through Vela and inspect the recorded response.
    Http {
        /// HTTP method (e.g. GET, POST, PUT, PATCH, DELETE).
        method: String,
        /// Target HTTP or HTTPS URL.
        url: String,
        /// Request header in `Name: Value` format (repeatable).
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// Request body string, or `@path/to/file` to load from a file (`@-` for stdin).
        #[arg(short = 'd', long = "data", default_value = "")]
        body: String,
    },
    /// Send a native HTTP/2 gRPC unary request using loaded `.proto` schemas.
    Grpc {
        /// Target gRPC endpoint URL (e.g. `https://rpc.example.com` or `http://127.0.0.1:50051`).
        endpoint: String,
        /// Fully qualified `package.Service/Method` target (e.g. `user.v1.UserService/GetProfile`).
        service_method: String,
        /// gRPC metadata header in `Key: Value` format (repeatable).
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        /// JSON request body string, or `@path/to/file.json` to load from a file (`@-` for stdin).
        #[arg(short = 'd', long = "data", default_value = "{}")]
        body: String,
        /// Optional request timeout in milliseconds.
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
    /// List loaded `.proto` gRPC services, methods, types, and sample request JSON.
    GrpcMethods,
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
        Command::Mcp => rt.block_on(mcp::serve_stdio()),
        Command::Daemon {
            capture_port,
            mitm,
            no_capture,
            data_dir,
        } => rt.block_on(daemon::run_daemon(daemon::DaemonOptions {
            capture_port,
            mitm,
            no_capture,
            data_dir,
            json_output,
        })),
        Command::Capture {
            action: CaptureCmd::Replay { id, assertions },
        } => {
            let result = rt.block_on(send_ipc_request("capture.replay", json!({ "id": id })));
            match result {
                Ok(mut data) => {
                    let mut failed_count = 0usize;
                    if !assertions.is_empty() {
                        let report = asserts::evaluate_assertions(&data["exchange"], &assertions);
                        failed_count = report.failed_count;
                        if let Some(obj) = data.as_object_mut() {
                            obj.insert("assertions".into(), report.to_json());
                            if !report.passed {
                                obj.insert("ok".into(), json!(false));
                                obj.insert(
                                    "error".into(),
                                    json!(format!("{failed_count} assertion(s) failed")),
                                );
                            }
                        }
                    }
                    if json_output {
                        println!("{}", serde_json::to_string_pretty(&data)?);
                    } else {
                        print_human("capture.replay", &data);
                    }
                    if failed_count > 0 {
                        bail!("{failed_count} replay assertion(s) failed");
                    }
                    Ok(())
                }
                Err(err) => Err(report_cli_error(err.into(), json_output)),
            }
        }
        Command::Capture {
            action:
                CaptureCmd::Watch {
                    host,
                    method,
                    status,
                    process,
                    query,
                    regex,
                    protocol,
                    rule,
                    body_query,
                    body_regex,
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
                "query": query,
                "regex": regex,
                "protocol": protocol,
                "rule": rule,
                "body_query": body_query,
                "body_regex": body_regex,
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
                    } else if (op == "rules.show" || op == "rules.from_capture") && !json_output {
                        if let Some(yaml) =
                            data["raw_yaml"].as_str().or_else(|| data["yaml"].as_str())
                        {
                            print!("{yaml}");
                            if !yaml.ends_with('\n') {
                                println!();
                            }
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

fn read_text_arg(file: &str) -> Result<String> {
    if file == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .context("failed to read from stdin")?;
        Ok(buf)
    } else {
        std::fs::read_to_string(file).with_context(|| format!("failed to read {file}"))
    }
}

fn read_data_arg(raw: &str) -> Result<String> {
    if let Some(path) = raw.strip_prefix('@') {
        read_text_arg(path)
    } else {
        Ok(raw.to_owned())
    }
}

fn parse_grpc_service_method(raw: &str) -> Result<(String, String)> {
    let trimmed = raw.trim().trim_start_matches('/');
    let Some((service, method)) = trimmed.split_once('/') else {
        bail!("invalid gRPC target `{raw}` (expected `package.Service/Method`)");
    };
    let service = service.trim();
    let method = method.trim();
    if service.is_empty() || method.is_empty() || method.contains('/') {
        bail!("invalid gRPC target `{raw}` (expected `package.Service/Method`)");
    }
    Ok((service.to_owned(), method.to_owned()))
}

fn read_bytes_or_base64_arg(input: &str) -> Result<Vec<u8>> {
    if input == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .read_to_end(&mut buf)
            .context("failed to read binary payload from stdin")?;
        return Ok(buf);
    }
    let path = Path::new(input);
    if path.exists() && path.is_file() {
        return std::fs::read(path).with_context(|| format!("failed to read {}", path.display()));
    }
    base64::engine::general_purpose::STANDARD
        .decode(input.trim())
        .with_context(|| format!("`{input}` is neither an existing file nor valid base64"))
}

pub(crate) fn parse_duration_secs(raw: &str) -> Result<u64> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        bail!("duration cannot be empty");
    }
    if let Some(s) = trimmed.strip_suffix('s') {
        return s
            .parse::<u64>()
            .with_context(|| format!("invalid duration `{raw}`"));
    }
    if let Some(m) = trimmed.strip_suffix('m') {
        return m
            .parse::<u64>()
            .map(|v| v.saturating_mul(60))
            .with_context(|| format!("invalid duration `{raw}`"));
    }
    if let Some(h) = trimmed.strip_suffix('h') {
        return h
            .parse::<u64>()
            .map(|v| v.saturating_mul(3600))
            .with_context(|| format!("invalid duration `{raw}`"));
    }
    if let Some(d) = trimmed.strip_suffix('d') {
        return d
            .parse::<u64>()
            .map(|v| v.saturating_mul(86400))
            .with_context(|| format!("invalid duration `{raw}`"));
    }
    trimmed.parse::<u64>().with_context(|| {
        format!("invalid duration `{raw}` (use e.g. `15m`, `1h`, `300s`, or `900`)")
    })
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
        Command::Plugin {
            action:
                PluginCmd::New {
                    name,
                    lang,
                    dir,
                    install,
                    link,
                },
        } => {
            let parent = match dir {
                Some(d) => d,
                None => std::env::current_dir().context("resolve current directory")?,
            };
            let created = scaffold_external_plugin(&parent, &name, &lang)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut installed = None;
            if install {
                let res = send_ipc_request(
                    "plugin.install",
                    json!({
                        "path": created.to_string_lossy(),
                        "link": link,
                    }),
                )
                .await?;
                installed = Some(res["installed"].clone());
            }
            return Ok((
                "plugin.new".to_owned(),
                json!({
                    "created": created,
                    "lang": lang,
                    "installed": installed,
                }),
            ));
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
                query,
                regex,
                protocol,
                rule,
                body_query,
                body_regex,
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
                    "query": query,
                    "regex": regex,
                    "protocol": protocol,
                    "rule": rule,
                    "body_query": body_query,
                    "body_regex": body_regex,
                    "stream": stream,
                    "limit": limit,
                }),
            ),
            CaptureCmd::Wait {
                host,
                path,
                method,
                status,
                query,
                regex,
                protocol,
                rule,
                body_query,
                body_regex,
                timeout,
            } => (
                "capture.wait",
                json!({
                    "host": host,
                    "path": path,
                    "method": method,
                    "status": status,
                    "query": query,
                    "regex": regex,
                    "protocol": protocol,
                    "rule": rule,
                    "body_query": body_query,
                    "body_regex": body_regex,
                    "timeout": timeout,
                }),
            ),
            CaptureCmd::Show { id, format, diff } => {
                let mut data = send_ipc_request("capture.show", json!({ "id": id })).await?;
                if let Some(obj) = data.as_object_mut() {
                    obj.insert("_cli_format".into(), json!(format.as_str()));
                    obj.insert("_cli_diff".into(), json!(diff));
                }
                return Ok(("capture.show".to_owned(), data));
            }
            CaptureCmd::Bundle { id } => ("capture.bundle", json!({ "id": id })),
            CaptureCmd::Replay { .. } => unreachable!(),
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
            CaptureCmd::ExportSession { path } => {
                ("capture.export_session", json!({ "path": path }))
            }
            CaptureCmd::ImportSession { path } => {
                ("capture.import_session", json!({ "path": path }))
            }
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
        Command::Rules { action } => match action {
            RulesPackCmd::List => ("rules.list", json!({})),
            RulesPackCmd::Show { name } => ("rules.show", json!({ "name": name })),
            RulesPackCmd::FromCapture { id } => ("rules.from_capture", json!({ "id": id })),
            RulesPackCmd::Validate { file } => {
                let yaml = read_text_arg(&file)?;
                ("rules.validate", json!({ "yaml": yaml }))
            }
            RulesPackCmd::Test {
                file,
                method,
                url,
                status,
                body,
                response_body,
            } => {
                let yaml = read_text_arg(&file)?;
                (
                    "rules.test",
                    json!({
                        "yaml": yaml,
                        "input": {
                            "method": method,
                            "url": url,
                            "status": status,
                            "request_body": body,
                            "response_body": response_body,
                        }
                    }),
                )
            }
            RulesPackCmd::Apply {
                file,
                ephemeral,
                ttl,
            } => {
                let yaml = read_text_arg(&file)?;
                let ttl_secs = ttl.as_deref().map(parse_duration_secs).transpose()?;
                (
                    "rules.apply",
                    json!({
                        "yaml": yaml,
                        "ephemeral": ephemeral,
                        "ttl_secs": ttl_secs,
                    }),
                )
            }
            RulesPackCmd::Enable { name } => (
                "rules.set_enabled",
                json!({ "name": name, "enabled": true }),
            ),
            RulesPackCmd::Disable { name } => (
                "rules.set_enabled",
                json!({ "name": name, "enabled": false }),
            ),
            RulesPackCmd::Remove { name } => ("rules.remove", json!({ "name": name })),
            RulesPackCmd::ClearEphemeral => ("rules.clear_ephemeral", json!({})),
            RulesPackCmd::Reload => ("rules.reload", json!({})),
        },
        Command::Plugin { action } => match action {
            PluginCmd::List => ("plugin.list", json!({})),
            PluginCmd::Inspect { id } => ("plugin.inspect", json!({ "id": id })),
            PluginCmd::New { .. } => unreachable!(),
            PluginCmd::Install { path, link } => (
                "plugin.install",
                json!({ "path": path.to_string_lossy(), "link": link }),
            ),
            PluginCmd::Remove { id } => ("plugin.remove", json!({ "id": id })),
            PluginCmd::Test { id, method, input } => {
                let params_val = match input {
                    Some(raw) => {
                        let text = if let Some(path) = raw.strip_prefix('@') {
                            std::fs::read_to_string(path)
                                .with_context(|| format!("failed to read {path}"))?
                        } else {
                            raw
                        };
                        serde_json::from_str::<Value>(&text)
                            .context("invalid JSON passed to --input")?
                    }
                    None => Value::Null,
                };
                if params_val.is_null() {
                    ("plugin.test", json!({ "id": id, "method": method }))
                } else {
                    (
                        "plugin.test",
                        json!({ "id": id, "method": method, "params": params_val }),
                    )
                }
            }
            PluginCmd::Enable { id } => {
                ("plugin.set_enabled", json!({ "id": id, "enabled": true }))
            }
            PluginCmd::Disable { id } => {
                ("plugin.set_enabled", json!({ "id": id, "enabled": false }))
            }
            PluginCmd::Reload => ("plugin.reload", json!({})),
            PluginCmd::Protobuf { action } => match action {
                ProtobufCmd::Status => ("plugin.protobuf.status", json!({})),
                ProtobufCmd::Apply { file } => {
                    let yaml = read_text_arg(&file)?;
                    ("plugin.protobuf.save", json!({ "yaml": yaml }))
                }
                ProtobufCmd::AddDir { dir } => (
                    "plugin.protobuf.add_dir",
                    json!({ "dir": dir.to_string_lossy() }),
                ),
                ProtobufCmd::RemoveDir { dir } => (
                    "plugin.protobuf.remove_dir",
                    json!({ "dir": dir.to_string_lossy() }),
                ),
                ProtobufCmd::AddMapping {
                    id,
                    url,
                    method,
                    req,
                    res,
                } => (
                    "plugin.protobuf.add_mapping",
                    json!({
                        "id": id,
                        "url": url,
                        "method": method,
                        "request_type": req,
                        "response_type": res,
                    }),
                ),
                ProtobufCmd::RemoveMapping { id } => {
                    ("plugin.protobuf.remove_mapping", json!({ "id": id }))
                }
                ProtobufCmd::Decode {
                    message_type,
                    input,
                } => {
                    let raw = read_bytes_or_base64_arg(&input)?;
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&raw);
                    (
                        "plugin.protobuf.decode",
                        json!({
                            "message_type": message_type,
                            "payload_base64": b64,
                        }),
                    )
                }
            },
        },
        Command::Call { action } => match action {
            CallCmd::Http {
                method,
                url,
                headers,
                body,
            } => {
                let body_text = read_data_arg(&body)?;
                (
                    "client.http",
                    json!({
                        "method": method.to_ascii_uppercase(),
                        "url": url,
                        "headers": headers,
                        "body": body_text,
                    }),
                )
            }
            CallCmd::Grpc {
                endpoint,
                service_method,
                headers,
                body,
                timeout_ms,
            } => {
                let (service, method) = parse_grpc_service_method(&service_method)?;
                let body_json = read_data_arg(&body)?;
                (
                    "client.grpc",
                    json!({
                        "endpoint": endpoint,
                        "service": service,
                        "method": method,
                        "headers": headers,
                        "body_json": body_json,
                        "timeout_ms": timeout_ms,
                    }),
                )
            }
            CallCmd::GrpcMethods => ("proto.methods", json!({})),
        },
        Command::Update { .. }
        | Command::Doctor
        | Command::Mcp
        | Command::Daemon { .. }
        | Command::Skill { .. } => {
            unreachable!()
        }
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
            let fmt = data["_cli_format"].as_str().unwrap_or("summary");
            let show_diff = data["_cli_diff"].as_bool().unwrap_or(false);
            let ex = &data["exchange"];
            match fmt {
                "curl" => {
                    println!("{}", data["curl"].as_str().unwrap_or(""));
                    return;
                }
                "fetch" => {
                    println!("{}", data["fetch"].as_str().unwrap_or(""));
                    return;
                }
                "python" => {
                    println!("{}", data["python"].as_str().unwrap_or(""));
                    return;
                }
                "raw" => {
                    print!("{}", data["raw_http"].as_str().unwrap_or(""));
                    return;
                }
                "decoded" => {
                    let body = ex["decoded_response_body"]
                        .as_str()
                        .or_else(|| data["pretty_response_body"].as_str())
                        .unwrap_or("");
                    println!("{body}");
                    return;
                }
                _ => {}
            }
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
            if let Some(proto) = ex["protocol_tag"].as_str() {
                let ty = ex["decoded_response_type"]
                    .as_str()
                    .or_else(|| ex["decoded_request_type"].as_str())
                    .unwrap_or("wire-format");
                println!("Protocol: {proto} ({ty})");
            }
            if let Some(hits) = ex["matched_rules"].as_array()
                && !hits.is_empty()
            {
                println!("\n--- Matched Rules ({}) ---", hits.len());
                for h in hits {
                    println!(
                        "[{}] {}/{}: {}",
                        h["stage"].as_str().unwrap_or(""),
                        h["pack"].as_str().unwrap_or(""),
                        h["rule_id"].as_str().unwrap_or(""),
                        h["summary"].as_str().unwrap_or(""),
                    );
                }
            }
            if show_diff {
                if let Some(orig_req) = ex["original_request_body"].as_str() {
                    println!("\n--- Request Body (Original) ---\n{orig_req}");
                    println!(
                        "\n--- Request Body (Rewritten) ---\n{}",
                        data["pretty_request_body"].as_str().unwrap_or("")
                    );
                }
                if let Some(orig_res) = ex["original_response_body"].as_str() {
                    println!("\n--- Response Body (Original) ---\n{orig_res}");
                    println!(
                        "\n--- Response Body (Rewritten) ---\n{}",
                        data["pretty_response_body"].as_str().unwrap_or("")
                    );
                }
                if ex["original_request_body"].is_null() && ex["original_response_body"].is_null() {
                    println!("\n(No rewrite diff recorded for this exchange)");
                }
                return;
            }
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
        "capture.replay" => {
            let ex = &data["exchange"];
            println!(
                "Replayed #{} -> #{} {} {} -> {} ({} ms)",
                data["replayed_from"].as_u64().unwrap_or(0),
                ex["id"].as_u64().unwrap_or(0),
                ex["method"].as_str().unwrap_or(""),
                ex["url"].as_str().unwrap_or(""),
                ex["status"]
                    .as_u64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                ex["elapsed_ms"].as_u64().unwrap_or(0),
            );
            if let Some(report) = data["assertions"].as_object() {
                if let Some(results) = report.get("results").and_then(Value::as_array) {
                    for row in results {
                        let passed = row["passed"].as_bool().unwrap_or(false);
                        let badge = if passed { "[PASS]" } else { "[FAIL]" };
                        let expr = row["expr"].as_str().unwrap_or("");
                        let msg = row["message"].as_str().unwrap_or("");
                        let actual = row["actual"].as_str().unwrap_or("-");
                        if passed {
                            println!("  {badge} {expr} (actual={actual})");
                        } else {
                            println!("  {badge} {expr} -> {msg}");
                        }
                    }
                }
                println!(
                    "Assertions: {}/{} passed",
                    report
                        .get("passed_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    report.get("total").and_then(Value::as_u64).unwrap_or(0),
                );
            }
        }
        "capture.compose" | "client.http" | "client.grpc" => {
            let ex = &data["exchange"];
            let label = match op {
                "client.grpc" => "gRPC",
                "client.http" => "HTTP",
                _ => "Composed",
            };
            println!(
                "{label} #{} {} {} -> {} ({} ms)",
                ex["id"].as_u64().unwrap_or(0),
                ex["method"].as_str().unwrap_or(""),
                ex["url"].as_str().unwrap_or(""),
                ex["status"]
                    .as_u64()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "-".into()),
                ex["elapsed_ms"].as_u64().unwrap_or(0),
            );
            if let Some(trailers) = ex["response_trailers"].as_array()
                && !trailers.is_empty()
            {
                println!("\n--- Response Trailers ---");
                for t in trailers {
                    println!(
                        "{}: {}",
                        t["name"].as_str().unwrap_or(""),
                        t["value"].as_str().unwrap_or("")
                    );
                }
            }
            let body = ex["decoded_response_body"]
                .as_str()
                .or_else(|| ex["response_body"].as_str())
                .unwrap_or("");
            if !body.is_empty() {
                println!("\n--- Response Body ---\n{body}");
            }
        }
        "proto.methods" => {
            if let Some(methods) = data["methods"].as_array() {
                if methods.is_empty() {
                    println!(
                        "No gRPC methods loaded. Add `.proto` directories with `vela plugin protobuf add-dir <dir>`."
                    );
                } else {
                    for m in methods {
                        println!(
                            "{}  ({} -> {})",
                            m["full_path"].as_str().unwrap_or(""),
                            m["input_type"].as_str().unwrap_or(""),
                            m["output_type"].as_str().unwrap_or(""),
                        );
                    }
                }
            }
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
        "rules.list" => {
            if let Some(packs) = data["packs"].as_array() {
                if packs.is_empty() {
                    println!("No YAML rule packs loaded.");
                } else {
                    println!(
                        "{:<22} {:<8} {:<14} {:<6} {:<6}",
                        "PACK", "STATE", "SOURCE", "RULES", "HITS"
                    );
                    for p in packs {
                        println!(
                            "{:<22} {:<8} {:<14} {:<6} {:<6}",
                            p["name"].as_str().unwrap_or(""),
                            if p["enabled"].as_bool().unwrap_or(false) {
                                "on"
                            } else {
                                "off"
                            },
                            p["source"].as_str().unwrap_or(""),
                            p["rule_count"].as_u64().unwrap_or(0),
                            p["hit_count"].as_u64().unwrap_or(0),
                        );
                    }
                }
            }
        }
        "plugin.list"
        | "plugin.set_enabled"
        | "plugin.reload"
        | "plugin.protobuf.save"
        | "plugin.protobuf.add_dir"
        | "plugin.protobuf.remove_dir"
        | "plugin.protobuf.add_mapping"
        | "plugin.protobuf.remove_mapping" => {
            if let Some(plugins) = data["plugins"].as_array() {
                println!(
                    "{:<24} {:<10} {:<17} {:<6} {:<26} UI SURFACES",
                    "ID", "ORIGIN", "KIND", "STATE", "NAME"
                );
                for p in plugins {
                    let origin = match p["origin"].as_str().unwrap_or("external") {
                        "built_in" => "built-in",
                        _ if p["official"].as_bool().unwrap_or(false) => "official",
                        _ => "custom",
                    };
                    let surfaces = p["ui_surfaces"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    println!(
                        "{:<24} {:<10} {:<17} {:<6} {:<26} {}",
                        p["id"].as_str().unwrap_or(""),
                        origin,
                        p["kind"].as_str().unwrap_or(""),
                        if p["enabled"].as_bool().unwrap_or(false) {
                            "on"
                        } else {
                            "off"
                        },
                        p["name"].as_str().unwrap_or(""),
                        surfaces,
                    );
                }
            }
            println!(
                "Protobuf schemas: {} files · {} services · {} message types",
                data["protobuf_loaded_files"].as_u64().unwrap_or(0),
                data["protobuf_services"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0),
                data["protobuf_message_types"].as_u64().unwrap_or(0),
            );
            if let Some(err) = data["protobuf_error"].as_str() {
                println!("Protobuf error: {err}");
            }
        }
        "plugin.new" => {
            println!(
                "Scaffolded external plugin ({}) at {}",
                data["lang"].as_str().unwrap_or("python"),
                data["created"].as_str().unwrap_or(""),
            );
            if let Some(id) = data["installed"]["id"].as_str() {
                println!("Installed and enabled as `{id}`.");
            } else {
                println!(
                    "Run `vela plugin install {} --link` to activate it.",
                    data["created"].as_str().unwrap_or("")
                );
            }
        }
        "plugin.install" => {
            println!(
                "Installed plugin `{}` ({})",
                data["installed"]["id"].as_str().unwrap_or(""),
                data["installed"]["name"].as_str().unwrap_or(""),
            );
        }
        "plugin.remove" => {
            println!(
                "Removed plugin `{}`: {}",
                data["id"].as_str().unwrap_or(""),
                data["removed"].as_bool().unwrap_or(false),
            );
        }
        "plugin.protobuf.status" => {
            println!(
                "Config: {}\nLoaded: {} files · {} services · {} messages",
                data["config_path"].as_str().unwrap_or(""),
                data["loaded_files"].as_u64().unwrap_or(0),
                data["services"].as_array().map(|a| a.len()).unwrap_or(0),
                data["message_types"].as_u64().unwrap_or(0),
            );
            if let Some(dirs) = data["config"]["include_dirs"].as_array()
                && !dirs.is_empty()
            {
                println!("\nInclude Dirs:");
                for d in dirs {
                    println!("  - {}", d.as_str().unwrap_or(""));
                }
            }
            if let Some(svcs) = data["services"].as_array()
                && !svcs.is_empty()
            {
                println!("\nServices:");
                for s in svcs {
                    println!("  - {}", s.as_str().unwrap_or(""));
                }
            }
            if let Some(err) = data["error"].as_str() {
                println!("\nError: {err}");
            }
        }
        "plugin.protobuf.decode" => {
            println!(
                "{}",
                data["pretty_text"]
                    .as_str()
                    .unwrap_or_else(|| data["json"].as_str().unwrap_or(""))
            );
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

    #[test]
    fn parses_human_readable_ttl_durations() {
        assert_eq!(parse_duration_secs("300").ok(), Some(300));
        assert_eq!(parse_duration_secs("300s").ok(), Some(300));
        assert_eq!(parse_duration_secs("15m").ok(), Some(900));
        assert_eq!(parse_duration_secs("2h").ok(), Some(7200));
        assert_eq!(parse_duration_secs("1d").ok(), Some(86400));
        assert!(parse_duration_secs("bad").is_err());
    }

    #[test]
    fn parses_grpc_service_and_method_targets() {
        assert_eq!(
            parse_grpc_service_method("user.v1.UserService/GetProfile").ok(),
            Some(("user.v1.UserService".into(), "GetProfile".into()))
        );
        assert_eq!(
            parse_grpc_service_method("/user.v1.UserService/GetProfile").ok(),
            Some(("user.v1.UserService".into(), "GetProfile".into()))
        );
        assert!(parse_grpc_service_method("missing-slash").is_err());
        assert!(parse_grpc_service_method("svc/").is_err());
        assert!(parse_grpc_service_method("/method").is_err());
        assert!(parse_grpc_service_method("a/b/c").is_err());
    }

    #[test]
    fn reads_inline_and_at_file_data_args() -> Result<()> {
        assert_eq!(read_data_arg(r#"{"ok":true}"#)?, r#"{"ok":true}"#);
        let dir = tempfile::tempdir()?;
        let payload_path = dir.path().join("body.json");
        std::fs::write(&payload_path, r#"{"from_file":1}"#)?;
        let arg = format!("@{}", payload_path.display());
        assert_eq!(read_data_arg(&arg)?, r#"{"from_file":1}"#);
        Ok(())
    }
}
