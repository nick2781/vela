//! Objective exit-IP geolocation probing for active proxy nodes and multi-hop transit relays.
//!
//! Never guesses geographic location from node display names: spawns a short-lived, isolated
//! Concord probe instance with per-node `listeners:` (`proxy: <node>`) on ephemeral loopback ports,
//! queries real exit IP geolocation (`ipwho.is` with `ipapi.co` fallback), caches results by node
//! config fingerprint, and tears down the probe process immediately.

use futures_util::future::join_all;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;
use vela_domain::{ConnectionSnapshot, NodeExitGeo, NodeGeoSnapshot, OutboundMode, ProxySnapshot};

const GEO_PRIMARY: &str = "https://ipwho.is/?fields=success,ip,country,country_code,region,city,latitude,longitude,connection";
const GEO_FALLBACK: &str = "https://ipapi.co/json/";
const DIRECT_DOMESTIC_GEO: &str = "https://api.live.bilibili.com/xlive/web-room/v1/index/getIpInfo";
const CACHE_FILE: &str = "node-geo-cache.json";
const CACHE_SCHEMA_VERSION: u32 = 2;
const SUCCESS_TTL_SECS: u64 = 6 * 60 * 60;
const FAILURE_BACKOFF_SECS: u64 = 5 * 60;
const MAX_BATCH_NODES: usize = 4;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct PersistedCache {
    #[serde(default)]
    schema: u32,
    origin: Option<NodeExitGeo>,
    nodes: BTreeMap<String, NodeExitGeo>,
}

struct TrackerState {
    origin: Option<NodeExitGeo>,
    nodes: BTreeMap<String, NodeExitGeo>,
    in_flight: HashSet<String>,
    origin_in_flight: bool,
    failed_at: HashMap<String, Instant>,
    origin_failed_at: Option<Instant>,
}

impl TrackerState {
    fn snapshot(&self) -> NodeGeoSnapshot {
        let mut probing: Vec<String> = self.in_flight.iter().cloned().collect();
        probing.sort();
        let mut failed: Vec<String> = self
            .failed_at
            .iter()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(FAILURE_BACKOFF_SECS))
            .map(|(k, _)| k.clone())
            .collect();
        failed.sort();
        NodeGeoSnapshot {
            origin: self.origin.clone(),
            nodes: self.nodes.clone(),
            probing,
            failed,
        }
    }

    fn persisted(&self) -> PersistedCache {
        PersistedCache {
            schema: CACHE_SCHEMA_VERSION,
            origin: self.origin.clone(),
            nodes: self.nodes.clone(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct NodeGeoTracker {
    data_root: PathBuf,
    tx: watch::Sender<Arc<NodeGeoSnapshot>>,
    state: Arc<Mutex<TrackerState>>,
}

impl NodeGeoTracker {
    pub(crate) fn load(data_root: PathBuf, tx: watch::Sender<Arc<NodeGeoSnapshot>>) -> Self {
        let persisted: PersistedCache = std::fs::read(data_root.join(CACHE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let now = now_secs();
        let origin = (persisted.schema >= CACHE_SCHEMA_VERSION)
            .then_some(persisted.origin)
            .flatten()
            .filter(|g| now.saturating_sub(g.probed_at) < SUCCESS_TTL_SECS);
        let nodes = persisted
            .nodes
            .into_iter()
            .filter(|(_, g)| now.saturating_sub(g.probed_at) < SUCCESS_TTL_SECS)
            .collect();
        let state = TrackerState {
            origin,
            nodes,
            in_flight: HashSet::new(),
            origin_in_flight: false,
            failed_at: HashMap::new(),
            origin_failed_at: None,
        };
        let snap = Arc::new(state.snapshot());
        tx.send_replace(snap);
        Self {
            data_root,
            tx,
            state: Arc::new(Mutex::new(state)),
        }
    }

    fn publish_and_save(&self) {
        let (snap, persisted) = {
            let Ok(guard) = self.state.lock() else {
                return;
            };
            (Arc::new(guard.snapshot()), guard.persisted())
        };
        self.tx.send_replace(snap);
        let path = self.data_root.join(CACHE_FILE);
        if let Ok(bytes) = serde_json::to_vec_pretty(&persisted) {
            let _ = vela_config::write_atomic(&path, &bytes);
        }
    }

    fn publish_only(&self) {
        let Ok(guard) = self.state.lock() else {
            return;
        };
        self.tx.send_replace(Arc::new(guard.snapshot()));
    }

    /// Probes any uncached active hop nodes (and direct origin if missing) in the background.
    /// Does nothing when not protected or when all active nodes are already cached/in-flight.
    pub(crate) fn ensure_active_probed(
        &self,
        concord_path: Option<PathBuf>,
        mode: OutboundMode,
        proxies: &ProxySnapshot,
        connections: &ConnectionSnapshot,
        tun_active: bool,
    ) {
        // 1. Ensure local DIRECT origin exit IP is probed in Rule/Direct modes (skipped in Global
        // mode because Global forces all traffic through the single global proxy and cannot
        // objectively verify Direct vs Rules).
        let need_origin = if mode == OutboundMode::Global {
            false
        } else {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            let fresh = guard
                .origin
                .as_ref()
                .is_some_and(|g| now_secs().saturating_sub(g.probed_at) < SUCCESS_TTL_SECS);
            let backed_off = guard
                .origin_failed_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(FAILURE_BACKOFF_SECS));
            if !fresh
                && !backed_off
                && !guard.origin_in_flight
                && (!tun_active || guard.origin.is_none())
            {
                guard.origin_in_flight = true;
                true
            } else {
                false
            }
        };
        if need_origin {
            let tracker = self.clone();
            tokio::spawn(async move {
                let res = probe_direct_origin().await;
                if let Ok(mut guard) = tracker.state.lock() {
                    guard.origin_in_flight = false;
                    match res {
                        Ok(geo) => {
                            guard.origin = Some(geo);
                            guard.origin_failed_at = None;
                        }
                        Err(_) => {
                            guard.origin_failed_at = Some(Instant::now());
                        }
                    }
                }
                tracker.publish_and_save();
            });
        }

        // 2. Collect active proxy/transit nodes to probe via ephemeral Concord listeners.
        let Some(concord_exe) = concord_path.filter(|p| p.is_file()) else {
            return;
        };
        let candidates = extract_active_probe_targets(mode, proxies, connections);
        if candidates.is_empty() {
            return;
        }

        let runtime_path = self.data_root.join("runtime-config.yaml");
        let Ok(raw_yaml) = std::fs::read_to_string(&runtime_path) else {
            return;
        };
        let Ok(runtime_val) = vela_config::decode_yaml(&raw_yaml) else {
            return;
        };

        let mut to_probe: Vec<(String, String)> = Vec::new();
        {
            let Ok(mut guard) = self.state.lock() else {
                return;
            };
            let now = now_secs();
            for node in candidates {
                if to_probe.len() >= MAX_BATCH_NODES {
                    break;
                }
                if guard.in_flight.contains(&node) {
                    continue;
                }
                if guard
                    .failed_at
                    .get(&node)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(FAILURE_BACKOFF_SECS))
                {
                    continue;
                }
                let fp = node_fingerprint(&runtime_val, &node);
                let fresh = guard.nodes.get(&node).is_some_and(|g| {
                    g.fingerprint == fp && now.saturating_sub(g.probed_at) < SUCCESS_TTL_SECS
                });
                if fresh {
                    continue;
                }
                guard.in_flight.insert(node.clone());
                to_probe.push((node, fp));
            }
        }
        if to_probe.is_empty() {
            return;
        }
        self.publish_only();

        let tracker = self.clone();
        let data_root = self.data_root.clone();
        tokio::spawn(async move {
            let results =
                probe_nodes_via_concord(&concord_exe, &data_root, &runtime_val, &to_probe).await;
            {
                let Ok(mut guard) = tracker.state.lock() else {
                    return;
                };
                for (node, fp) in &to_probe {
                    guard.in_flight.remove(node);
                    match results.get(node) {
                        Some(geo) => {
                            let mut entry = geo.clone();
                            entry.node = node.clone();
                            entry.fingerprint = fp.clone();
                            guard.nodes.insert(node.clone(), entry);
                            guard.failed_at.remove(node);
                        }
                        None => {
                            guard.failed_at.insert(node.clone(), Instant::now());
                        }
                    }
                }
            }
            tracker.publish_and_save();
        });
    }
}

fn is_builtin_policy(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "DIRECT" | "REJECT" | "REJECT-DROP" | "PASS" | "COMPATIBLE" | "GLOBAL"
    )
}

fn expand_target_nodes(
    proxies: &ProxySnapshot,
    target: &str,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    if target.is_empty() || is_builtin_policy(target) || !visited.insert(target.to_owned()) {
        return;
    }
    if let Some(group) = proxies.groups.iter().find(|g| g.name == target) {
        if group.kind.eq_ignore_ascii_case("relay") {
            for hop in &group.nodes {
                expand_target_nodes(proxies, &hop.name, visited, out);
            }
            return;
        }
        if !group.selected.is_empty() {
            expand_target_nodes(proxies, &group.selected, visited, out);
            return;
        }
    }
    if let Some(node) = proxies
        .groups
        .iter()
        .flat_map(|g| g.nodes.iter())
        .find(|n| n.name == target)
        && let Some(dialer) = node.dialer_proxy.as_deref()
    {
        expand_target_nodes(proxies, dialer, visited, out);
    }
    if !out.iter().any(|existing| existing == target) {
        out.push(target.to_owned());
    }
}

/// Extracts up to `MAX_BATCH_NODES` active proxy / transit-relay node names from live traffic
/// (or the primary selected group when no proxied connections are active yet).
pub(crate) fn extract_active_probe_targets(
    mode: OutboundMode,
    proxies: &ProxySnapshot,
    connections: &ConnectionSnapshot,
) -> Vec<String> {
    if mode == OutboundMode::Direct {
        return Vec::new();
    }
    let mut targets: Vec<String> = Vec::new();
    if mode == OutboundMode::Rule {
        let mut counts: HashMap<String, usize> = HashMap::new();
        let mut chains_by_key: HashMap<String, Vec<String>> = HashMap::new();
        for conn in &connections.active {
            let Some(last) = conn.chains.last() else {
                continue;
            };
            if is_builtin_policy(last) {
                continue;
            }
            let mut leaves = Vec::new();
            let mut visited = HashSet::new();
            for (idx, seg) in conn.chains.iter().enumerate() {
                let is_group = proxies.groups.iter().any(|g| g.name == *seg);
                if idx == 0 && is_group && conn.chains.len() > 1 {
                    continue;
                }
                expand_target_nodes(proxies, seg, &mut visited, &mut leaves);
            }
            if !leaves.is_empty() {
                let key = leaves.join("->");
                *counts.entry(key.clone()).or_insert(0) += 1;
                chains_by_key.entry(key).or_insert(leaves);
            }
        }
        let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (key, _) in ranked.into_iter().take(3) {
            if let Some(leaves) = chains_by_key.get(&key) {
                for node in leaves {
                    if !targets.contains(node) {
                        targets.push(node.clone());
                    }
                }
            }
        }
    }
    if targets.is_empty()
        && let Some(group) = proxies
            .groups
            .iter()
            .find(|g| {
                g.name != "GLOBAL" && !g.selected.is_empty() && !is_builtin_policy(&g.selected)
            })
            .or_else(|| {
                proxies
                    .groups
                    .iter()
                    .find(|g| !g.selected.is_empty() && !is_builtin_policy(&g.selected))
            })
    {
        let mut visited = HashSet::new();
        expand_target_nodes(proxies, &group.name, &mut visited, &mut targets);
    }
    targets.truncate(MAX_BATCH_NODES);
    targets
}

fn node_fingerprint(runtime_cfg: &Value, node_name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(node_name.as_bytes());
    let mut visited = HashSet::new();
    let mut queue = vec![node_name.to_owned()];
    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(entry) = runtime_cfg
            .get("proxies")
            .and_then(Value::as_array)
            .and_then(|arr| {
                arr.iter()
                    .find(|p| p.get("name").and_then(Value::as_str) == Some(name.as_str()))
            })
        {
            if let Ok(bytes) = serde_json::to_vec(entry) {
                hasher.update(&bytes);
            }
            if let Some(dialer) = entry.get("dialer-proxy").and_then(Value::as_str) {
                queue.push(dialer.to_owned());
            }
        } else if let Some(providers) = runtime_cfg.get("proxy-providers")
            && let Ok(bytes) = serde_json::to_vec(providers)
        {
            hasher.update(&bytes);
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in digest.iter().take(8) {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn absolutize_provider_paths(providers: &mut Value, data_root: &Path) {
    let Some(map) = providers.as_object_mut() else {
        return;
    };
    for provider in map.values_mut() {
        if let Some(obj) = provider.as_object_mut()
            && let Some(raw_path) = obj.get("path").and_then(Value::as_str)
        {
            let p = Path::new(raw_path);
            if p.is_relative() {
                obj.insert(
                    "path".into(),
                    Value::String(data_root.join(p).to_string_lossy().into_owned()),
                );
            }
        }
    }
}

fn build_probe_config(
    runtime_cfg: &Value,
    data_root: &Path,
    ctrl_port: u16,
    node_ports: &[(String, u16)],
    system_dns: &[String],
) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("mixed-port".into(), json!(0));
    out.insert(
        "external-controller".into(),
        json!(format!("127.0.0.1:{ctrl_port}")),
    );
    out.insert("mode".into(), json!("rule"));
    out.insert("log-level".into(), json!("silent"));
    out.insert("ipv6".into(), json!(false));

    if let Some(proxies) = runtime_cfg.get("proxies") {
        out.insert("proxies".into(), proxies.clone());
    }
    if let Some(groups) = runtime_cfg.get("proxy-groups") {
        out.insert("proxy-groups".into(), groups.clone());
    }
    if let Some(providers) = runtime_cfg.get("proxy-providers") {
        let mut cloned = providers.clone();
        absolutize_provider_paths(&mut cloned, data_root);
        out.insert("proxy-providers".into(), cloned);
    }
    if let Some(dns) = runtime_cfg.get("dns") {
        let mut dns_cfg = dns.clone();
        if let Some(obj) = dns_cfg.as_object_mut() {
            obj.remove("listen");
            if !system_dns.is_empty() {
                for key in [
                    "nameserver",
                    "default-nameserver",
                    "direct-nameserver",
                    "proxy-server-nameserver",
                ] {
                    if let Some(arr) = obj.get_mut(key).and_then(Value::as_array_mut) {
                        let mut replaced = Vec::new();
                        for item in arr.drain(..) {
                            if item
                                .as_str()
                                .is_some_and(|s| s.trim().eq_ignore_ascii_case("system"))
                            {
                                for server in system_dns {
                                    replaced.push(Value::String(server.clone()));
                                }
                            } else {
                                replaced.push(item);
                            }
                        }
                        *arr = replaced;
                    }
                }
            }
        }
        out.insert("dns".into(), dns_cfg);
    }

    let listeners: Vec<Value> = node_ports
        .iter()
        .enumerate()
        .map(|(idx, (node, port))| {
            json!({
                "name": format!("probe-{idx}"),
                "type": "mixed",
                "port": port,
                "listen": "127.0.0.1",
                "proxy": node,
            })
        })
        .collect();
    out.insert("listeners".into(), Value::Array(listeners));
    out.insert("rules".into(), json!(["MATCH,REJECT"]));
    Value::Object(out)
}

fn reserve_port() -> Option<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").ok()?;
    listener.local_addr().ok().map(|addr| addr.port())
}

async fn probe_nodes_via_concord(
    concord_exe: &Path,
    data_root: &Path,
    runtime_cfg: &Value,
    nodes: &[(String, String)],
) -> HashMap<String, NodeExitGeo> {
    let mut results = HashMap::new();
    let Some(ctrl_port) = reserve_port() else {
        return results;
    };
    let mut node_ports = Vec::with_capacity(nodes.len());
    for (node, _) in nodes {
        if let Some(port) = reserve_port() {
            node_ports.push((node.clone(), port));
        }
    }
    if node_ports.is_empty() {
        return results;
    }
    let Ok(temp) = tempfile::Builder::new().prefix("vela-geo-probe-").tempdir() else {
        return results;
    };
    let system_dns = tokio::task::spawn_blocking(vela_platform::system_dns_servers)
        .await
        .unwrap_or_default();
    let probe_val = build_probe_config(runtime_cfg, data_root, ctrl_port, &node_ports, &system_dns);
    let Ok(yaml) = vela_config::encode_yaml(&probe_val) else {
        return results;
    };
    let cfg_path = temp.path().join("probe.yaml");
    if tokio::fs::write(&cfg_path, yaml).await.is_err() {
        return results;
    }

    let mut cmd = tokio::process::Command::new(concord_exe);
    cmd.args(["run", "-d"])
        .arg(temp.path())
        .arg("-f")
        .arg(&cfg_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let Ok(mut child) = cmd.spawn() else {
        return results;
    };

    // Wait briefly for the ephemeral Concord controller to listen (~30ms typically).
    let ctrl_client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_millis(400))
        .build()
        .ok();
    let mut ready = false;
    if let Some(client) = &ctrl_client {
        let url = format!("http://127.0.0.1:{ctrl_port}/version");
        for _ in 0..30 {
            if client
                .get(&url)
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    if ready {
        let probed = join_all(node_ports.iter().map(|(node, port)| {
            let node = node.clone();
            let port = *port;
            async move { (node, lookup_geo_via_proxy(port).await.ok()) }
        }))
        .await;
        for (node, geo) in probed {
            if let Some(geo) = geo {
                results.insert(node, geo);
            }
        }
    }

    let _ = child.kill().await;
    let _ = child.wait().await;
    results
}

async fn probe_direct_origin() -> Result<NodeExitGeo, ()> {
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(6))
        .user_agent(vela_domain::USER_AGENT)
        .build()
        .map_err(|_| ())?;
    // Prefer a domestic DIRECT endpoint first so users behind corporate overseas gateways
    // measure their true physical DIRECT egress (e.g. Shanghai ISP) rather than an overseas
    // transit gateway. Overseas users automatically fall through to ipwho.is / ipapi.co.
    if let Ok(resp) = client.get(DIRECT_DOMESTIC_GEO).send().await
        && resp.status().is_success()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(geo) = parse_domestic_direct_geo(&val)
    {
        return Ok(geo);
    }
    lookup_geo_with_client(&client, "__origin__").await
}

fn parse_domestic_direct_geo(value: &Value) -> Option<NodeExitGeo> {
    if value["code"].as_i64() != Some(0) {
        return None;
    }
    let data = value.get("data")?;
    let ip = data["addr"].as_str()?.trim().to_owned();
    let country = data["country"].as_str().unwrap_or_default().trim();
    let country_code = match country {
        "中国" => "CN",
        "中国香港" | "香港" => "HK",
        "中国台湾" | "台湾" => "TW",
        "中国澳门" | "澳门" => "MO",
        _ => return None,
    };
    let lat: f32 = data["latitude"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| data["latitude"].as_f64().map(|v| v as f32))?;
    let lon: f32 = data["longitude"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| data["longitude"].as_f64().map(|v| v as f32))?;
    if ip.is_empty() || !lat.is_finite() || !lon.is_finite() || (lat == 0.0 && lon == 0.0) {
        return None;
    }
    let city = data["city"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| data["province"].as_str().filter(|s| !s.trim().is_empty()))
        .unwrap_or(country)
        .trim()
        .to_owned();
    Some(NodeExitGeo {
        node: "__origin__".into(),
        ip,
        country_code: country_code.into(),
        country: country.into(),
        city,
        latitude: lat,
        longitude: lon,
        isp: data["isp"].as_str().unwrap_or_default().trim().to_owned(),
        probed_at: now_secs(),
        fingerprint: String::new(),
    })
}

async fn lookup_geo_via_proxy(port: u16) -> Result<NodeExitGeo, ()> {
    let proxy = reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).map_err(|_| ())?;
    let client = Client::builder()
        .no_proxy()
        .proxy(proxy)
        .timeout(Duration::from_secs(8))
        .user_agent(vela_domain::USER_AGENT)
        .build()
        .map_err(|_| ())?;
    lookup_geo_with_client(&client, "").await
}

async fn lookup_geo_with_client(client: &Client, node: &str) -> Result<NodeExitGeo, ()> {
    if let Ok(resp) = client.get(GEO_PRIMARY).send().await
        && resp.status().is_success()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(geo) = parse_ipwho_geo(&val, node)
    {
        return Ok(geo);
    }
    if let Ok(resp) = client.get(GEO_FALLBACK).send().await
        && resp.status().is_success()
        && let Ok(val) = resp.json::<Value>().await
        && let Some(geo) = parse_ipapi_geo(&val, node)
    {
        return Ok(geo);
    }
    Err(())
}

fn parse_ipwho_geo(value: &Value, node: &str) -> Option<NodeExitGeo> {
    if value["success"].as_bool() == Some(false) {
        return None;
    }
    let ip = value["ip"].as_str()?.trim().to_owned();
    let lat = value["latitude"].as_f64()? as f32;
    let lon = value["longitude"].as_f64()? as f32;
    if ip.is_empty() || !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    Some(NodeExitGeo {
        node: node.to_owned(),
        ip,
        country_code: value["country_code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        country: value["country"].as_str().unwrap_or_default().to_owned(),
        city: value["city"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| value["region"].as_str())
            .unwrap_or_default()
            .to_owned(),
        latitude: lat,
        longitude: lon,
        isp: value["connection"]["isp"]
            .as_str()
            .or_else(|| value["connection"]["org"].as_str())
            .unwrap_or_default()
            .to_owned(),
        probed_at: now_secs(),
        fingerprint: String::new(),
    })
}

fn parse_ipapi_geo(value: &Value, node: &str) -> Option<NodeExitGeo> {
    if value["error"].as_bool() == Some(true) {
        return None;
    }
    let ip = value["ip"].as_str()?.trim().to_owned();
    let lat = value["latitude"].as_f64()? as f32;
    let lon = value["longitude"].as_f64()? as f32;
    if ip.is_empty() || !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    Some(NodeExitGeo {
        node: node.to_owned(),
        ip,
        country_code: value["country_code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        country: value["country_name"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        city: value["city"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| value["region"].as_str())
            .unwrap_or_default()
            .to_owned(),
        latitude: lat,
        longitude: lon,
        isp: value["org"].as_str().unwrap_or_default().to_owned(),
        probed_at: now_secs(),
        fingerprint: String::new(),
    })
}

/// Deterministic offline exit-IP dataset for `--mock` mode (uses RFC 5737 TEST-NET IPs).
pub(crate) fn demo_node_geo() -> NodeGeoSnapshot {
    let now = now_secs();
    let mut nodes = BTreeMap::new();
    for (node, ip, cc, country, city, lat, lon, isp) in [
        (
            "HK-01",
            "203.0.113.11",
            "HK",
            "Hong Kong",
            "Hong Kong",
            22.32,
            114.17,
            "Demo HKIX Transit",
        ),
        (
            "JP-01",
            "203.0.113.22",
            "JP",
            "Japan",
            "Tokyo",
            35.68,
            139.65,
            "Demo Tokyo Edge",
        ),
        (
            "SG-01",
            "198.51.100.33",
            "SG",
            "Singapore",
            "Singapore",
            1.29,
            103.85,
            "Demo Singapore Edge",
        ),
        (
            "DE-01",
            "198.51.100.44",
            "DE",
            "Germany",
            "Frankfurt",
            50.11,
            8.68,
            "Demo Frankfurt Edge",
        ),
    ] {
        nodes.insert(
            node.to_owned(),
            NodeExitGeo {
                node: node.to_owned(),
                ip: ip.to_owned(),
                country_code: cc.to_owned(),
                country: country.to_owned(),
                city: city.to_owned(),
                latitude: lat,
                longitude: lon,
                isp: isp.to_owned(),
                probed_at: now,
                fingerprint: "demo".into(),
            },
        );
    }
    NodeGeoSnapshot {
        origin: Some(NodeExitGeo {
            node: "__origin__".into(),
            ip: "192.0.2.10".into(),
            country_code: "CN".into(),
            country: "China".into(),
            city: "Shanghai".into(),
            latitude: 31.23,
            longitude: 121.47,
            isp: "Local ISP".into(),
            probed_at: now,
            fingerprint: "demo".into(),
        }),
        nodes,
        probing: Vec::new(),
        failed: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_domain::{Connection, ProxyGroup, ProxyNode};

    #[test]
    fn parses_ipwho_and_ipapi_geolocation_responses() -> Result<(), Box<dyn std::error::Error>> {
        let ipwho = json!({
            "success": true,
            "ip": "186.240.245.53",
            "country": "Singapore",
            "country_code": "SG",
            "city": "Singapore",
            "latitude": 1.2896,
            "longitude": 103.8501,
            "connection": { "isp": "Example Transit" }
        });
        let g1 = parse_ipwho_geo(&ipwho, "Node-A").ok_or("expected ipwho geo")?;
        assert_eq!(g1.ip, "186.240.245.53");
        assert_eq!(g1.country_code, "SG");
        assert_eq!(g1.flag_emoji(), "🇸🇬");
        assert!((g1.latitude - 1.2896).abs() < 0.01);

        let ipapi = json!({
            "ip": "203.0.113.9",
            "country_code": "JP",
            "country_name": "Japan",
            "city": "Tokyo",
            "latitude": 35.6895,
            "longitude": 139.6917,
            "org": "Example JP"
        });
        let g2 = parse_ipapi_geo(&ipapi, "Node-B").ok_or("expected ipapi geo")?;
        assert_eq!(g2.country_code, "JP");
        assert_eq!(g2.flag_emoji(), "🇯🇵");
        assert_eq!(g2.place_label(), "Tokyo");

        let domestic = json!({
            "code": 0,
            "data": {
                "addr": "180.169.125.52",
                "country": "中国",
                "province": "上海",
                "city": "上海",
                "isp": "电信",
                "latitude": "31.224349",
                "longitude": "121.476753"
            }
        });
        let g3 = parse_domestic_direct_geo(&domestic).ok_or("expected domestic direct geo")?;
        assert_eq!(g3.country_code, "CN");
        assert_eq!(g3.flag_emoji(), "🇨🇳");
        assert_eq!(g3.place_label(), "上海");
        assert!((g3.latitude - 31.224).abs() < 0.01);
        Ok(())
    }

    #[test]
    fn builds_isolated_concord_probe_config_with_per_node_listeners() {
        let runtime = json!({
            "mixed-port": 7897,
            "tun": { "enable": true },
            "dns": { "enable": true, "listen": "127.0.0.1:1053", "nameserver": ["system"] },
            "proxies": [{ "name": "Node-1", "type": "ss" }],
            "proxy-providers": { "P1": { "type": "file", "path": "./nodes.yaml" } },
            "rules": ["MATCH,DIRECT"]
        });
        let cfg = build_probe_config(
            &runtime,
            Path::new("/tmp/vela-home"),
            19901,
            &[("Node-1".into(), 19902)],
            &["172.24.4.79".into()],
        );
        assert!(cfg.get("tun").is_none());
        assert_eq!(cfg["mixed-port"], 0);
        assert_eq!(cfg["dns"]["nameserver"], json!(["172.24.4.79"]));
        assert!(cfg["dns"].get("listen").is_none());
        assert_eq!(cfg["listeners"][0]["proxy"], "Node-1");
        assert_eq!(cfg["listeners"][0]["port"], 19902);
        assert_eq!(
            cfg["proxy-providers"]["P1"]["path"],
            "/tmp/vela-home/./nodes.yaml"
        );
        assert_eq!(cfg["rules"], json!(["MATCH,REJECT"]));
    }

    #[test]
    fn extracts_dialer_proxy_and_relay_hops_for_probing() {
        let proxies = ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "AI".into(),
                kind: "Selector".into(),
                selected: "Exit-Node".into(),
                nodes: vec![
                    ProxyNode {
                        name: "Transit-Node".into(),
                        protocol: "Shadowsocks".into(),
                        delay_ms: Some(30),
                        dialer_proxy: None,
                    },
                    ProxyNode {
                        name: "Exit-Node".into(),
                        protocol: "VLESS".into(),
                        delay_ms: Some(80),
                        dialer_proxy: Some("Transit-Node".into()),
                    },
                ],
            }],
        };
        let conns = ConnectionSnapshot {
            active: vec![Connection {
                id: "1".into(),
                host: "api.example.test".into(),
                chains: vec!["AI".into(), "Exit-Node".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let targets = extract_active_probe_targets(OutboundMode::Rule, &proxies, &conns);
        assert_eq!(targets, vec!["Transit-Node", "Exit-Node"]);
    }
}
