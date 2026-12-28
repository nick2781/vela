use bytes::Bytes;
use flate2::read::GzDecoder;
use http_body_util::{BodyExt, Full};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode, Uri,
    body::{Body as HyperBody, Frame as HyperFrame, Incoming},
    header::{HeaderName, HeaderValue},
    service::service_fn,
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use qrcode::{Color, QrCode};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use reqwest::Client;
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use std::{
    collections::{HashMap, VecDeque},
    io::Read as _,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{oneshot, watch},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use vela_domain::{
    BreakpointDecision, BreakpointPhase, BreakpointRule, CAPTURE_CAPACITY, CaptureAction,
    CaptureConfig, CaptureHeader, CaptureSnapshot, CapturedExchange, ComposeRequest,
    FrameDirection, GrpcClientRequest, MAX_CAPTURED_BODY_BYTES, MAX_CAPTURED_FRAMES,
    PendingBreakpoint, RewriteKind, RuleHitRecord, RuleHitStage, RulePackSummary, SimulatorDevice,
    StreamFrame, StreamKind, VelaError, encode_base64, glob_match, host_matches_mitm,
    parse_sse_frames,
};
use vela_plugin::{PayloadMeta, PluginRegistry, RequestContext, ResponseContext};

struct CaAuthority {
    cert_pem: String,
    key_pem: String,
    fingerprint: String,
    leaf_cache: Mutex<HashMap<String, Arc<ServerConfig>>>,
    upstream_client_cfg: Mutex<Option<Arc<ClientConfig>>>,
}

fn build_ca_params() -> CertificateParams {
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "Vela Local Capture Root CA");
    dn.push(DnType::OrganizationName, "Vela Network Toolbox");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params
}

impl CaAuthority {
    fn load_or_create(dir: &Path) -> Result<Self, VelaError> {
        let ca_dir = dir.join("ca");
        let cert_path = ca_dir.join("vela-root-ca.pem");
        let key_path = ca_dir.join("vela-root-ca-key.pem");

        let (cert_pem, key_pem) = if cert_path.exists() && key_path.exists() {
            let cert = std::fs::read_to_string(&cert_path)
                .map_err(|e| VelaError::Io(e.kind().to_string()))?;
            let key = std::fs::read_to_string(&key_path)
                .map_err(|e| VelaError::Io(e.kind().to_string()))?;
            (cert, key)
        } else {
            let key_pair = KeyPair::generate().map_err(|_| VelaError::Response)?;
            let cert = build_ca_params()
                .self_signed(&key_pair)
                .map_err(|_| VelaError::Response)?;
            let cert_pem = cert.pem();
            let key_pem = key_pair.serialize_pem();
            std::fs::create_dir_all(&ca_dir).map_err(|e| VelaError::Io(e.kind().to_string()))?;
            vela_config::write_atomic(&cert_path, cert_pem.as_bytes())?;
            vela_config::write_atomic(&key_path, key_pem.as_bytes())?;
            (cert_pem, key_pem)
        };

        let fingerprint = short_fingerprint(&cert_pem);
        Ok(Self {
            cert_pem,
            key_pem,
            fingerprint,
            leaf_cache: Mutex::new(HashMap::new()),
            upstream_client_cfg: Mutex::new(None),
        })
    }

    fn upstream_client_config(&self) -> Result<Arc<ClientConfig>, VelaError> {
        if let Ok(guard) = self.upstream_client_cfg.lock()
            && let Some(cached) = guard.as_ref()
        {
            return Ok(cached.clone());
        }

        let mut roots = RootCertStore::empty();
        let native = rustls_native_certs::load_native_certs();
        for cert in native.certs {
            let _ = roots.add(cert);
        }
        if !self.cert_pem.is_empty()
            && let Ok(ca_der) = CertificateDer::from_pem_slice(self.cert_pem.as_bytes())
        {
            let _ = roots.add(ca_der);
        }

        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| VelaError::Response)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let config = Arc::new(config);
        if let Ok(mut guard) = self.upstream_client_cfg.lock() {
            *guard = Some(config.clone());
        }
        Ok(config)
    }

    fn server_config_for(&self, host: &str) -> Result<Arc<ServerConfig>, VelaError> {
        let key_host = host.to_ascii_lowercase();
        if let Ok(guard) = self.leaf_cache.lock()
            && let Some(cached) = guard.get(&key_host)
        {
            return Ok(cached.clone());
        }

        let ca_key = KeyPair::from_pem(&self.key_pem).map_err(|_| VelaError::Response)?;
        let ca_cert = build_ca_params()
            .self_signed(&ca_key)
            .map_err(|_| VelaError::Response)?;

        let leaf_key = KeyPair::generate().map_err(|_| VelaError::Response)?;
        let mut params =
            CertificateParams::new(vec![key_host.clone()]).map_err(|_| VelaError::Response)?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, key_host.clone());
        params.distinguished_name = dn;
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        if let Ok(ip) = key_host.parse::<IpAddr>() {
            params.subject_alt_names = vec![SanType::IpAddress(ip)];
        }
        let leaf_cert = params
            .signed_by(&leaf_key, &ca_cert, &ca_key)
            .map_err(|_| VelaError::Response)?;

        let leaf_der = CertificateDer::from(leaf_cert.der().to_vec());
        let ca_der = CertificateDer::from_pem_slice(self.cert_pem.as_bytes())
            .map_err(|_| VelaError::Response)?;
        let key_der = PrivateKeyDer::from_pem_slice(leaf_key.serialize_pem().as_bytes())
            .map_err(|_| VelaError::Response)?;

        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|_| VelaError::Response)?
            .with_no_client_auth()
            .with_single_cert(vec![leaf_der, ca_der], key_der)
            .map_err(|_| VelaError::Response)?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        let config = Arc::new(config);

        if let Ok(mut guard) = self.leaf_cache.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(key_host, config.clone());
        }
        Ok(config)
    }
}

fn short_fingerprint(pem: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in pem.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        (hash >> 56) & 0xff,
        (hash >> 48) & 0xff,
        (hash >> 40) & 0xff,
        (hash >> 32) & 0xff,
        (hash >> 24) & 0xff,
        (hash >> 16) & 0xff,
        (hash >> 8) & 0xff,
        hash & 0xff,
    )
}

fn build_qr(text: &str) -> Vec<Vec<bool>> {
    let Ok(code) = QrCode::new(text.as_bytes()) else {
        return Vec::new();
    };
    code.to_colors()
        .chunks(code.width())
        .map(|line| line.iter().map(|&c| c == Color::Dark).collect())
        .collect()
}

async fn detect_lan_ipv4() -> Option<Ipv4Addr> {
    if let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await
        && socket
            .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
            .await
            .is_ok()
        && let Ok(local) = socket.local_addr()
        && let IpAddr::V4(ip) = local.ip()
        && ip.is_private()
    {
        return Some(ip);
    }
    // When TUN mode or a VPN owns the default route (e.g. 198.18.0.1), the UDP probe
    // no longer resolves to the physical Wi-Fi / Ethernet NIC. Fall back to querying
    // physical macOS interfaces so mobile devices on the same LAN always get the real IP.
    #[cfg(target_os = "macos")]
    {
        for iface in [
            "en0", "en1", "en2", "en3", "en4", "en5", "en6", "en7", "en8",
        ] {
            let Ok(output) = tokio::process::Command::new("/usr/sbin/ipconfig")
                .args(["getifaddr", iface])
                .output()
                .await
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let raw = String::from_utf8_lossy(&output.stdout);
            if let Ok(ip) = raw.trim().parse::<Ipv4Addr>()
                && ip.is_private()
            {
                return Some(ip);
            }
        }
    }
    None
}

pub(super) struct SharedState {
    config: RwLock<CaptureConfig>,
    exchanges: Mutex<VecDeque<CapturedExchange>>,
    pending_bps: Mutex<HashMap<u64, (PendingBreakpoint, oneshot::Sender<BreakpointDecision>)>>,
    next_id: AtomicU64,
    next_bp_id: AtomicU64,
    upstream_port: AtomicU64,
    ca: Arc<CaAuthority>,
    plugins: Arc<PluginRegistry>,
    tx: watch::Sender<Arc<CaptureSnapshot>>,
    running: Mutex<bool>,
    listen_addr: Mutex<String>,
    lan_addr: Mutex<Option<String>>,
    ca_url: Mutex<Option<String>>,
    ca_qr: Mutex<Vec<Vec<bool>>>,
    last_error: Mutex<Option<String>>,
}

impl SharedState {
    fn publish(&self) {
        let config = self.config.read().map(|g| g.clone()).unwrap_or_default();
        let exchanges = self
            .exchanges
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default();
        let mut pending_breakpoints: Vec<PendingBreakpoint> = self
            .pending_bps
            .lock()
            .map(|g| g.values().map(|(bp, _)| bp.clone()).collect())
            .unwrap_or_default();
        pending_breakpoints.sort_by_key(|bp| bp.id);
        let running = self.running.lock().map(|g| *g).unwrap_or(false);
        let listen_addr = self
            .listen_addr
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let lan_addr = self.lan_addr.lock().map(|g| g.clone()).unwrap_or(None);
        let ca_url = self.ca_url.lock().map(|g| g.clone()).unwrap_or(None);
        let ca_qr = self.ca_qr.lock().map(|g| g.clone()).unwrap_or_default();
        let last_error = self.last_error.lock().map(|g| g.clone()).unwrap_or(None);
        let total_captured = self.next_id.load(Ordering::Relaxed);
        self.tx.send_replace(Arc::new(CaptureSnapshot {
            running,
            listen_addr,
            lan_addr,
            ca_url,
            ca_qr,
            ca_fingerprint: self.ca.fingerprint.clone(),
            config,
            exchanges,
            pending_breakpoints,
            rule_packs: self.plugins.rule_pack_summaries(),
            total_captured,
            last_error,
        }));
    }

    async fn pause_at_breakpoint(&self, mut bp: PendingBreakpoint) -> Option<BreakpointDecision> {
        let id = self.next_bp_id.fetch_add(1, Ordering::Relaxed) + 1;
        bp.id = id;
        let (tx, rx) = oneshot::channel();
        if let Ok(mut guard) = self.pending_bps.lock() {
            guard.insert(id, (bp, tx));
        }
        self.publish();
        let decision = tokio::time::timeout(Duration::from_secs(120), rx)
            .await
            .ok()
            .and_then(Result::ok);
        if let Ok(mut guard) = self.pending_bps.lock() {
            guard.remove(&id);
        }
        self.publish();
        decision
    }

    pub(super) fn resolve_breakpoint(
        &self,
        id: u64,
        decision: BreakpointDecision,
    ) -> Result<(), VelaError> {
        let sender = self
            .pending_bps
            .lock()
            .ok()
            .and_then(|mut guard| guard.remove(&id).map(|(_, tx)| tx))
            .ok_or_else(|| {
                VelaError::Unavailable(format!("breakpoint #{id} is no longer pending"))
            })?;
        self.publish();
        let _ = sender.send(decision);
        Ok(())
    }

    pub(super) fn import_exchanges(&self, imported: Vec<CapturedExchange>) -> usize {
        let count = imported.len();
        if let Ok(mut guard) = self.exchanges.lock() {
            for mut ex in imported.into_iter().rev() {
                let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
                ex.id = id;
                guard.push_front(ex);
                while guard.len() > CAPTURE_CAPACITY {
                    guard.pop_back();
                }
            }
        }
        self.publish();
        count
    }

    fn record(&self, mut exchange: CapturedExchange) -> CapturedExchange {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        exchange.id = id;
        let recorded = exchange.clone();
        if let Ok(mut guard) = self.exchanges.lock() {
            guard.push_front(exchange);
            while guard.len() > CAPTURE_CAPACITY {
                guard.pop_back();
            }
        }
        self.publish();
        recorded
    }
}

pub(super) struct CaptureManager {
    data_dir: PathBuf,
    config_path: PathBuf,
    state: Arc<SharedState>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl CaptureManager {
    pub(super) fn new(
        data_dir: &Path,
        tx: watch::Sender<Arc<CaptureSnapshot>>,
        plugins: Arc<PluginRegistry>,
    ) -> Self {
        let config_path = data_dir.join("capture-config.json");
        let config: CaptureConfig = std::fs::read_to_string(&config_path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let ca = Arc::new(
            CaAuthority::load_or_create(data_dir).unwrap_or_else(|_| CaAuthority {
                cert_pem: String::new(),
                key_pem: String::new(),
                fingerprint: "unavailable".into(),
                leaf_cache: Mutex::new(HashMap::new()),
                upstream_client_cfg: Mutex::new(None),
            }),
        );
        let state = Arc::new(SharedState {
            config: RwLock::new(config),
            exchanges: Mutex::new(VecDeque::new()),
            pending_bps: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            next_bp_id: AtomicU64::new(0),
            upstream_port: AtomicU64::new(0),
            ca,
            plugins,
            tx,
            running: Mutex::new(false),
            listen_addr: Mutex::new(String::new()),
            lan_addr: Mutex::new(None),
            ca_url: Mutex::new(None),
            ca_qr: Mutex::new(Vec::new()),
            last_error: Mutex::new(None),
        });
        state.publish();
        Self {
            data_dir: data_dir.to_path_buf(),
            config_path,
            state,
            shutdown: None,
        }
    }

    pub(super) fn refresh_snapshot(&self) {
        self.state.publish();
    }

    pub(super) fn ca_cert_path(&self) -> PathBuf {
        self.data_dir.join("ca").join("vela-root-ca.pem")
    }

    pub(super) fn replay_state(&self) -> Arc<SharedState> {
        self.state.clone()
    }

    pub(super) fn resolve_breakpoint(
        &self,
        id: u64,
        decision: BreakpointDecision,
    ) -> Result<(), VelaError> {
        self.state.resolve_breakpoint(id, decision)
    }

    pub(super) fn set_upstream_port(&self, port: u16) {
        self.state
            .upstream_port
            .store(u64::from(port), Ordering::Relaxed);
    }

    pub(super) async fn sync_startup(&mut self) {
        let (enabled, port) = self
            .state
            .config
            .read()
            .map(|c| (c.enabled, c.listen_port))
            .unwrap_or((false, 9098));
        if enabled {
            let _ = self.start().await;
        } else {
            self.refresh_endpoints(port).await;
            self.state.publish();
        }
    }

    async fn refresh_endpoints(&self, port: u16) {
        let lan_ip = detect_lan_ipv4().await;
        let lan_addr = lan_ip.map(|ip| format!("{ip}:{port}"));
        let ca_url = Some("http://vela.ca".to_owned());
        let ca_qr = ca_url.as_deref().map(build_qr).unwrap_or_default();

        if let Ok(mut guard) = self.state.listen_addr.lock() {
            *guard = format!("127.0.0.1:{port}");
        }
        if let Ok(mut guard) = self.state.lan_addr.lock() {
            *guard = lan_addr;
        }
        if let Ok(mut guard) = self.state.ca_url.lock() {
            *guard = ca_url;
        }
        if let Ok(mut guard) = self.state.ca_qr.lock() {
            *guard = ca_qr;
        }
    }

    pub(super) async fn update_config(&mut self, config: CaptureConfig) -> Result<(), VelaError> {
        let previous = self
            .state
            .config
            .read()
            .map(|c| c.clone())
            .unwrap_or_default();
        if let Ok(mut guard) = self.state.config.write() {
            *guard = config.clone();
        }
        if let Ok(json) = serde_json::to_vec_pretty(&config) {
            let _ = vela_config::write_atomic(&self.config_path, &json);
        }
        let port_changed = previous.listen_port != config.listen_port;
        if config.enabled {
            if port_changed || self.shutdown.is_none() {
                self.stop();
                self.start().await?;
            } else {
                self.refresh_endpoints(config.listen_port).await;
                self.state.publish();
            }
        } else {
            self.stop();
            self.refresh_endpoints(config.listen_port).await;
            self.state.publish();
        }
        Ok(())
    }

    pub(super) fn clear(&self) {
        if let Ok(mut guard) = self.state.exchanges.lock() {
            guard.clear();
        }
        self.state.publish();
    }

    pub(super) fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Ok(mut running) = self.state.running.lock() {
            *running = false;
        }
        self.state.publish();
    }

    async fn start(&mut self) -> Result<(), VelaError> {
        let port = self
            .state
            .config
            .read()
            .map(|c| c.listen_port)
            .unwrap_or(9098);
        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
            Ok(listener) => listener,
            Err(err) => {
                if let Ok(mut last) = self.state.last_error.lock() {
                    *last = Some(format!("Capture proxy port {port}: {err}"));
                }
                if let Ok(mut running) = self.state.running.lock() {
                    *running = false;
                }
                self.state.publish();
                return Err(VelaError::Io(err.kind().to_string()));
            }
        };
        let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        self.refresh_endpoints(actual_port).await;
        if let Ok(mut guard) = self.state.last_error.lock() {
            *guard = None;
        }
        if let Ok(mut running) = self.state.running.lock() {
            *running = true;
        }
        self.state.publish();

        let (stop_tx, mut stop_rx) = oneshot::channel();
        self.shutdown = Some(stop_tx);
        let state = self.state.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    accepted = listener.accept() => {
                        let Ok((stream, peer)) = accepted else {
                            continue;
                        };
                        let state = state.clone();
                        tokio::spawn(async move {
                            let _ = handle_client(stream, peer, state).await;
                        });
                    }
                }
            }
        });
        Ok(())
    }
}

impl Drop for CaptureManager {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

fn now_ms_and_hms() -> (i64, String) {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default();
    let secs = (ms / 1000).rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    (ms, format!("{h:02}:{m:02}:{s:02}"))
}

async fn handle_client(
    stream: TcpStream,
    peer: SocketAddr,
    state: Arc<SharedState>,
) -> Result<(), VelaError> {
    let client_ip = peer.ip().to_string();
    let client_process = if peer.ip().is_loopback() {
        resolve_local_tcp_process(peer.port()).await
    } else {
        None
    };
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .await
        .map_err(|_| VelaError::Transport)?;
    if n == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0].to_owned();
    let target = parts[1].to_owned();
    let headers = read_headers(&mut reader).await?;

    if method.eq_ignore_ascii_case("CONNECT") {
        let mut stream = reader.into_inner();
        stream
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .map_err(|_| VelaError::Transport)?;
        stream.flush().await.map_err(|_| VelaError::Transport)?;

        let (host, port) = split_host_port(&target, 443);
        let config = state.config.read().map(|c| c.clone()).unwrap_or_default();
        if config.mitm_enabled
            && !state.ca.cert_pem.is_empty()
            && host_matches_mitm(&host, &config.mitm_hosts)
        {
            handle_mitm_tls(stream, &client_ip, client_process, &host, port, state).await
        } else {
            handle_raw_tunnel(stream, &client_ip, client_process, &host, port, state).await
        }
    } else {
        let host_header = headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("host"))
            .map(|h| h.value.clone())
            .unwrap_or_default();
        let host_only = host_header
            .split(':')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let target_lower = target.to_ascii_lowercase();
        let is_vela_ca_host = host_only == "vela.ca"
            || target_lower.starts_with("http://vela.ca")
            || target_lower.starts_with("https://vela.ca");
        let path_part = target
            .strip_prefix("http://vela.ca")
            .or_else(|| target.strip_prefix("https://vela.ca"))
            .unwrap_or(&target);

        // Charles-style CA cert download & mobile setup portal (http://vela.ca or http://<lan-ip>:<port>/ca)
        if path_part.eq_ignore_ascii_case("/ca/vela-root-ca.cer")
            || path_part.eq_ignore_ascii_case("/ca/vela-root-ca.der")
            || (is_vela_ca_host && path_part.ends_with(".cer"))
        {
            let mut stream = reader.into_inner();
            serve_ca_cert_der(&mut stream, &state.ca.cert_pem).await?;
            return Ok(());
        }
        if path_part.eq_ignore_ascii_case("/ca/vela-root-ca.crt")
            || path_part.eq_ignore_ascii_case("/ca/vela-root-ca.pem")
            || (is_vela_ca_host && (path_part.ends_with(".crt") || path_part.ends_with(".pem")))
        {
            let mut stream = reader.into_inner();
            serve_ca_cert(&mut stream, &state.ca.cert_pem).await?;
            return Ok(());
        }
        if is_vela_ca_host
            || path_part == "/ca"
            || path_part == "/ca/"
            || path_part == "/ssl"
            || path_part == "/ssl/"
        {
            let mut stream = reader.into_inner();
            serve_ca_portal(&mut stream, &state.ca.fingerprint).await?;
            return Ok(());
        }

        let url = if target.starts_with("http://") || target.starts_with("https://") {
            target.clone()
        } else {
            format!("http://{host_header}{target}")
        };
        let (host, path) = split_url_host_path(&url, &host_header, &target);
        if is_websocket_upgrade(&headers) {
            let (ws_host, ws_port) = split_host_port(&host_header, 80);
            let stream = reader.into_inner();
            return handle_websocket_exchange(
                stream,
                WsUpgradeInput {
                    client_ip: &client_ip,
                    client_process,
                    use_tls: false,
                    host: ws_host,
                    port: ws_port,
                    path,
                    method,
                    headers,
                },
                state,
            )
            .await;
        }

        let body_bytes = read_body(&mut reader, &headers).await?;
        let mut stream = reader.into_inner();
        execute_http_exchange(
            &mut stream,
            HttpExchangeInput {
                client_ip: &client_ip,
                client_process: client_process.as_deref(),
                scheme: "http",
                method,
                host,
                path,
                url,
                headers,
                body: body_bytes,
                default_action: CaptureAction::Passthrough,
                close_connection: true,
            },
            &state,
        )
        .await
        .map(|_| ())
    }
}

async fn handle_mitm_tls(
    stream: TcpStream,
    client_ip: &str,
    client_process: Option<String>,
    host: &str,
    port: u16,
    state: Arc<SharedState>,
) -> Result<(), VelaError> {
    let server_cfg = state.ca.server_config_for(host)?;
    let acceptor = TlsAcceptor::from(server_cfg);
    let tls_stream = acceptor
        .accept(stream)
        .await
        .map_err(|_| VelaError::Transport)?;
    let negotiated_alpn = tls_stream.get_ref().1.alpn_protocol().map(<[u8]>::to_vec);
    if negotiated_alpn.as_deref() == Some(b"h2") {
        return handle_mitm_h2(
            tls_stream,
            client_ip.to_owned(),
            client_process,
            host.to_owned(),
            port,
            state,
        )
        .await;
    }
    let mut reader = BufReader::new(tls_stream);

    // Handle up to 16 keep-alive requests on one MITM TLS connection.
    for req_idx in 0..16 {
        let mut request_line = String::new();
        let n = reader
            .read_line(&mut request_line)
            .await
            .map_err(|_| VelaError::Transport)?;
        if n == 0 {
            break;
        }
        let parts: Vec<&str> = request_line.split_whitespace().collect();
        if parts.len() < 2 {
            break;
        }
        let method = parts[0].to_owned();
        let path = parts[1].to_owned();
        let headers = read_headers(&mut reader).await?;
        if is_websocket_upgrade(&headers) {
            let tls_stream = reader.into_inner();
            return handle_websocket_exchange(
                tls_stream,
                WsUpgradeInput {
                    client_ip,
                    client_process,
                    use_tls: true,
                    host: host.to_owned(),
                    port,
                    path,
                    method,
                    headers,
                },
                state,
            )
            .await;
        }
        let body = read_body(&mut reader, &headers).await?;
        let host_port = if port == 443 {
            host.to_owned()
        } else {
            format!("{host}:{port}")
        };
        let url = if path.starts_with("http://") || path.starts_with("https://") {
            path.clone()
        } else {
            format!("https://{host_port}{path}")
        };
        let keep_alive = !headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("connection") && h.value.eq_ignore_ascii_case("close")
        });
        let close_connection = !keep_alive || req_idx == 15;
        let was_sse = execute_http_exchange(
            reader.get_mut(),
            HttpExchangeInput {
                client_ip,
                client_process: client_process.as_deref(),
                scheme: "https",
                method,
                host: host.to_owned(),
                path,
                url,
                headers,
                body,
                default_action: CaptureAction::Mitm,
                close_connection,
            },
            &state,
        )
        .await?;
        if !keep_alive || was_sse {
            break;
        }
    }
    Ok(())
}

struct ResponseBodyWithTrailers {
    data: Option<Bytes>,
    trailers: Option<HeaderMap>,
}

impl ResponseBodyWithTrailers {
    fn new(data: Vec<u8>, trailers: Vec<CaptureHeader>) -> Self {
        let data = if data.is_empty() {
            None
        } else {
            Some(Bytes::from(data))
        };
        let mut map = HeaderMap::new();
        for h in trailers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(h.name.as_bytes()),
                HeaderValue::from_str(&h.value),
            ) {
                map.append(name, val);
            }
        }
        let trailers = if map.is_empty() { None } else { Some(map) };
        Self { data, trailers }
    }
}

impl HyperBody for ResponseBodyWithTrailers {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<HyperFrame<Self::Data>, Self::Error>>> {
        if let Some(data) = self.data.take() {
            return Poll::Ready(Some(Ok(HyperFrame::data(data))));
        }
        if let Some(trailers) = self.trailers.take() {
            return Poll::Ready(Some(Ok(HyperFrame::trailers(trailers))));
        }
        Poll::Ready(None)
    }

    fn is_end_stream(&self) -> bool {
        self.data.is_none() && self.trailers.is_none()
    }
}

fn build_h2_response(
    status: u16,
    headers: &[CaptureHeader],
    body: Vec<u8>,
    trailers: Vec<CaptureHeader>,
) -> Response<ResponseBodyWithTrailers> {
    let status_code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
    let mut builder = Response::builder().status(status_code);
    for h in headers {
        let lower = h.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "connection"
                | "keep-alive"
                | "proxy-connection"
                | "transfer-encoding"
                | "upgrade"
                | "content-length"
        ) {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            builder = builder.header(name, val);
        }
    }
    builder
        .body(ResponseBodyWithTrailers::new(body, trailers))
        .unwrap_or_else(|_| Response::new(ResponseBodyWithTrailers::new(Vec::new(), Vec::new())))
}

struct H2PeerInfo {
    client_ip: String,
    client_process: Option<String>,
    host: String,
    host_port: String,
}

async fn handle_mitm_h2(
    tls_stream: tokio_rustls::server::TlsStream<TcpStream>,
    client_ip: String,
    client_process: Option<String>,
    host: String,
    port: u16,
    state: Arc<SharedState>,
) -> Result<(), VelaError> {
    let io = TokioIo::new(tls_stream);
    let host_port = if port == 443 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    let service = service_fn(move |req: Request<Incoming>| {
        let peer = H2PeerInfo {
            client_ip: client_ip.clone(),
            client_process: client_process.clone(),
            host: host.clone(),
            host_port: host_port.clone(),
        };
        let state = state.clone();
        async move {
            let resp = execute_h2_exchange(req, peer, state).await;
            Ok::<_, std::convert::Infallible>(resp)
        }
    });
    hyper::server::conn::http2::Builder::new(TokioExecutor::new())
        .serve_connection(io, service)
        .await
        .map_err(|_| VelaError::Transport)
}

struct UpstreamHttpResponse {
    status: u16,
    headers: Vec<CaptureHeader>,
    trailers: Vec<CaptureHeader>,
    body: Vec<u8>,
}

async fn forward_upstream_h2_or_h1(
    state: &Arc<SharedState>,
    method: &str,
    url: &str,
    headers: &[CaptureHeader],
    body: &[u8],
) -> Result<UpstreamHttpResponse, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid URL `{url}`: {e}"))?;
    let scheme = parsed.scheme();
    let target_host = parsed
        .host_str()
        .ok_or_else(|| format!("missing host in URL `{url}`"))?
        .to_owned();
    let target_port = parsed
        .port_or_known_default()
        .ok_or_else(|| format!("unsupported scheme `{scheme}`"))?;
    let mut path_and_query = parsed.path().to_owned();
    if let Some(q) = parsed.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }
    let default_port = if scheme == "https" { 443 } else { 80 };
    let authority = if target_port == default_port {
        target_host.clone()
    } else {
        format!("{target_host}:{target_port}")
    };

    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let tcp = if upstream_port != 0 {
        let mut s = tokio::time::timeout(
            Duration::from_secs(15),
            TcpStream::connect((Ipv4Addr::LOCALHOST, upstream_port)),
        )
        .await
        .map_err(|_| "upstream proxy connect timeout".to_owned())?
        .map_err(|e| format!("upstream proxy connect error: {e}"))?;
        let connect_req = format!(
            "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n\r\n"
        );
        s.write_all(connect_req.as_bytes())
            .await
            .map_err(|e| format!("upstream CONNECT write failed: {e}"))?;
        let mut buf = [0u8; 1024];
        let n = s
            .read(&mut buf)
            .await
            .map_err(|e| format!("upstream CONNECT read failed: {e}"))?;
        if !String::from_utf8_lossy(&buf[..n]).contains("200") {
            return Err("upstream proxy rejected CONNECT tunnel".into());
        }
        s
    } else {
        let connect_host = target_host.trim_matches(['[', ']']);
        tokio::time::timeout(
            Duration::from_secs(15),
            TcpStream::connect((connect_host, target_port)),
        )
        .await
        .map_err(|_| "upstream TCP connect timeout".to_owned())?
        .map_err(|e| format!("upstream TCP connect failed: {e}"))?
    };

    let hyper_method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);

    if scheme == "https" {
        let client_cfg = state
            .ca
            .upstream_client_config()
            .map_err(|e| format!("upstream TLS config error: {e}"))?;
        let server_name = ServerName::try_from(target_host.trim_matches(['[', ']']).to_owned())
            .map_err(|_| format!("invalid TLS server name `{target_host}`"))?;
        let tls = TlsConnector::from(client_cfg)
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("upstream TLS handshake failed: {e}"))?;
        let negotiated_h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");

        if negotiated_h2 {
            let uri = Uri::try_from(parsed.as_str())
                .map_err(|e| format!("invalid HTTP/2 URI `{url}`: {e}"))?;
            let mut req_builder = Request::builder().method(hyper_method).uri(uri);
            for h in headers {
                let lower = h.name.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "host"
                        | "connection"
                        | "keep-alive"
                        | "proxy-connection"
                        | "transfer-encoding"
                        | "upgrade"
                        | "content-length"
                ) {
                    continue;
                }
                if lower == "te" && !h.value.trim().eq_ignore_ascii_case("trailers") {
                    continue;
                }
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(h.name.as_bytes()),
                    HeaderValue::from_str(&h.value),
                ) {
                    req_builder = req_builder.header(name, val);
                }
            }
            let h2_req = req_builder
                .body(Full::new(Bytes::copy_from_slice(body)))
                .map_err(|e| format!("failed to build upstream HTTP/2 request: {e}"))?;
            let (mut sender, conn) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
                .handshake(TokioIo::new(tls))
                .await
                .map_err(|e| format!("upstream HTTP/2 handshake failed: {e}"))?;
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let resp = sender
                .send_request(h2_req)
                .await
                .map_err(|e| format!("upstream HTTP/2 request failed: {e}"))?;
            collect_hyper_response(resp).await
        } else {
            send_hyper_http1(
                tls,
                hyper_method,
                &path_and_query,
                &authority,
                headers,
                body,
            )
            .await
        }
    } else {
        send_hyper_http1(
            tcp,
            hyper_method,
            &path_and_query,
            &authority,
            headers,
            body,
        )
        .await
    }
}

async fn send_hyper_http1<T>(
    io_stream: T,
    method: Method,
    path_and_query: &str,
    authority: &str,
    headers: &[CaptureHeader],
    body: &[u8],
) -> Result<UpstreamHttpResponse, String>
where
    T: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let uri = Uri::try_from(path_and_query)
        .map_err(|e| format!("invalid HTTP/1.1 path `{path_and_query}`: {e}"))?;
    let mut req_builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", authority);
    for h in headers {
        let lower = h.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "connection" | "proxy-connection" | "transfer-encoding" | "content-length"
        ) {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            req_builder = req_builder.header(name, val);
        }
    }
    let h1_req = req_builder
        .body(Full::new(Bytes::copy_from_slice(body)))
        .map_err(|e| format!("failed to build upstream HTTP/1.1 request: {e}"))?;
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(io_stream))
        .await
        .map_err(|e| format!("upstream HTTP/1.1 handshake failed: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let resp = sender
        .send_request(h1_req)
        .await
        .map_err(|e| format!("upstream HTTP/1.1 request failed: {e}"))?;
    collect_hyper_response(resp).await
}

async fn collect_hyper_response(resp: Response<Incoming>) -> Result<UpstreamHttpResponse, String> {
    let status = resp.status().as_u16();
    let mut headers = Vec::new();
    for (k, v) in resp.headers() {
        if let Ok(val) = v.to_str() {
            headers.push(CaptureHeader {
                name: k.as_str().to_owned(),
                value: val.to_owned(),
            });
        }
    }
    let collected = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("failed to read upstream response body: {e}"))?;
    let mut trailers = Vec::new();
    if let Some(map) = collected.trailers() {
        for (k, v) in map {
            if let Ok(val) = v.to_str() {
                trailers.push(CaptureHeader {
                    name: k.as_str().to_owned(),
                    value: val.to_owned(),
                });
            }
        }
    }
    let body = collected.to_bytes().to_vec();
    Ok(UpstreamHttpResponse {
        status,
        headers,
        trailers,
        body,
    })
}

fn is_grpc_headers(
    req_headers: &[CaptureHeader],
    resp_headers: &[CaptureHeader],
    resp_trailers: &[CaptureHeader],
) -> bool {
    req_headers.iter().chain(resp_headers.iter()).any(|h| {
        h.name.eq_ignore_ascii_case("content-type")
            && h.value.to_ascii_lowercase().starts_with("application/grpc")
    }) || resp_trailers
        .iter()
        .any(|h| h.name.eq_ignore_ascii_case("grpc-status"))
}

async fn execute_h2_exchange(
    req: Request<Incoming>,
    peer: H2PeerInfo,
    state: Arc<SharedState>,
) -> Response<ResponseBodyWithTrailers> {
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();
    let config = state.config.read().map(|c| c.clone()).unwrap_or_default();

    let method = req.method().as_str().to_owned();
    let path = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_owned())
        .unwrap_or_else(|| "/".into());
    let authority = req
        .uri()
        .authority()
        .map(|a| a.as_str().to_owned())
        .unwrap_or_else(|| peer.host_port.clone());
    let host = req
        .uri()
        .host()
        .map(str::to_owned)
        .unwrap_or_else(|| peer.host.clone());
    let url = format!("https://{authority}{path}");

    let mut headers = Vec::new();
    let mut has_host = false;
    for (k, v) in req.headers() {
        if k.as_str().eq_ignore_ascii_case("host") {
            has_host = true;
        }
        if let Ok(val) = v.to_str() {
            headers.push(CaptureHeader {
                name: k.as_str().to_owned(),
                value: val.to_owned(),
            });
        }
    }
    if !has_host {
        headers.insert(
            0,
            CaptureHeader {
                name: "host".into(),
                value: authority,
            },
        );
    }

    let body = req
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes().to_vec())
        .unwrap_or_default();

    // 1. Network throttle: latency + simulated packet drop
    let throttled = config.throttle.applies_to(&peer.client_ip);
    if throttled {
        if config.throttle.latency_ms > 0 {
            tokio::time::sleep(Duration::from_millis(config.throttle.latency_ms)).await;
        }
        if should_drop(started_at_ms, config.throttle.packet_loss_pct) {
            let drop_body = b"Vela simulated packet drop (network throttling enabled)".to_vec();
            let resp_headers = vec![CaptureHeader {
                name: "content-type".into(),
                value: "text/plain; charset=utf-8".into(),
            }];
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: peer.client_ip,
                client_process: peer.client_process,
                method,
                scheme: "https".into(),
                host,
                path,
                url,
                status: Some(503),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: headers,
                response_headers: resp_headers.clone(),
                http_version: Some("HTTP/2".into()),
                request_body: decode_preview(&body, None),
                response_body: String::from_utf8_lossy(&drop_body).into_owned(),
                request_bytes: body.len(),
                response_bytes: drop_body.len(),
                action: CaptureAction::Dropped,
                protocol_tag: Some("H2".into()),
                note: Some("Simulated packet drop".into()),
                ..CapturedExchange::default()
            });
            return build_h2_response(503, &resp_headers, drop_body, Vec::new());
        }
    }

    // 1.5 Layer 2 Plugin Request Pipeline
    let original_url_before = url.clone();
    let pre_req_bytes = body.clone();
    let pre_req_headers = headers.clone();
    let mut plugin_req = RequestContext {
        method: method.clone(),
        url: url.clone(),
        original_url: None,
        host: host.clone(),
        path: path.clone(),
        client_ip: peer.client_ip.clone(),
        client_process: peer.client_process.clone(),
        headers: headers.clone(),
        body: body.clone(),
        hits: Vec::new(),
        mutated: false,
    };
    let _ = state.plugins.run_request_pipeline(&mut plugin_req);
    let original_req_body_opt = if plugin_req.mutated && plugin_req.body != pre_req_bytes {
        let pre_meta = PayloadMeta::from_request(
            &method,
            &original_url_before,
            &host,
            &path,
            &pre_req_headers,
        );
        Some(
            state
                .plugins
                .decode_payload(&pre_meta, &pre_req_bytes)
                .map(|d| d.pretty_text)
                .unwrap_or_else(|| decode_preview(&pre_req_bytes, None)),
        )
    } else {
        None
    };
    let mut matched_rules: Vec<RuleHitRecord> = plugin_req.hits.clone();

    // 1.8 Layer 2 Plugin Short-Circuit Mock (including map_local & mock.file & delay_ms)
    if let Ok(Some(plugin_mock)) = state.plugins.run_mock_pipeline(&plugin_req) {
        if plugin_mock.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(plugin_mock.delay_ms)).await;
        }
        let mut resp_headers = plugin_mock.headers;
        upsert_header(
            &mut resp_headers,
            "x-vela-mock",
            &format!("{}:{}", plugin_mock.hit.pack, plugin_mock.hit.rule_id),
        );
        let mock_note = format!(
            "Rule Mock · {}/{} ({})",
            plugin_mock.hit.pack, plugin_mock.hit.rule_id, plugin_mock.hit.summary
        );
        matched_rules.push(plugin_mock.hit);
        let req_meta = PayloadMeta::from_request(
            &plugin_req.method,
            &plugin_req.url,
            &plugin_req.host,
            &plugin_req.path,
            &plugin_req.headers,
        );
        let req_decoded = state.plugins.decode_payload(&req_meta, &plugin_req.body);
        let is_grpc = is_grpc_headers(&plugin_req.headers, &resp_headers, &[]);
        let protocol_tag = req_decoded
            .as_ref()
            .map(|d| d.protocol.clone())
            .or_else(|| Some(if is_grpc { "gRPC" } else { "H2" }.into()));
        let resp_body_clone = plugin_mock.body.clone();
        state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: peer.client_ip,
            client_process: peer.client_process,
            method: plugin_req.method,
            scheme: "https".into(),
            host: plugin_req.host,
            path: plugin_req.path,
            url: plugin_req.url.clone(),
            status: Some(plugin_mock.status),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: plugin_req.headers,
            response_headers: resp_headers.clone(),
            http_version: Some("HTTP/2".into()),
            request_body: decode_preview(&plugin_req.body, None),
            response_body: decode_preview(&plugin_mock.body, None),
            request_bytes: plugin_req.body.len(),
            response_bytes: plugin_mock.body.len(),
            action: CaptureAction::Mocked,
            matched_rules,
            original_url: (plugin_req.url != original_url_before).then_some(original_url_before),
            original_request_body: original_req_body_opt,
            protocol_tag,
            decoded_request_body: req_decoded.as_ref().map(|d| d.pretty_text.clone()),
            decoded_request_type: req_decoded.and_then(|d| d.message_type),
            note: Some(mock_note),
            ..CapturedExchange::default()
        });
        return build_h2_response(
            plugin_mock.status,
            &resp_headers,
            resp_body_clone,
            Vec::new(),
        );
    }

    // 2. Legacy Map Local / Mock Response check
    if let Some(mock) = config
        .mock_rules
        .iter()
        .find(|rule| rule.enabled && glob_match(&rule.url_pattern, &plugin_req.url))
    {
        let resp_headers = vec![
            CaptureHeader {
                name: "content-type".into(),
                value: if mock.content_type.trim().is_empty() {
                    "application/json; charset=utf-8".into()
                } else {
                    mock.content_type.clone()
                },
            },
            CaptureHeader {
                name: "x-vela-mock".into(),
                value: mock.url_pattern.clone(),
            },
        ];
        let body_bytes = mock.body.as_bytes().to_vec();
        state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: peer.client_ip,
            client_process: peer.client_process,
            method: plugin_req.method,
            scheme: "https".into(),
            host: plugin_req.host,
            path: plugin_req.path,
            url: plugin_req.url,
            status: Some(mock.status_code),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: plugin_req.headers,
            response_headers: resp_headers.clone(),
            http_version: Some("HTTP/2".into()),
            request_body: decode_preview(&plugin_req.body, None),
            response_body: truncate_str(&mock.body),
            request_bytes: plugin_req.body.len(),
            response_bytes: body_bytes.len(),
            action: CaptureAction::Mocked,
            matched_rules,
            protocol_tag: Some("H2".into()),
            note: Some(format!("Map Local: {}", mock.url_pattern)),
            ..CapturedExchange::default()
        });
        return build_h2_response(mock.status_code, &resp_headers, body_bytes, Vec::new());
    }

    // 3. Apply legacy Rewrite rules
    let mut final_method = plugin_req.method.clone();
    let mut final_url = plugin_req.url.clone();
    let mut req_headers = plugin_req.headers.clone();
    let mut req_body_bytes = plugin_req.body.clone();
    let mut extra_resp_headers: Vec<(String, String)> = Vec::new();
    let mut rewritten = plugin_req.mutated;
    let mut rewrite_note = matched_rules
        .last()
        .map(|h| format!("Rule {}/{}: {}", h.pack, h.rule_id, h.summary));

    for rule in &config.rewrite_rules {
        if !rule.enabled || !glob_match(&rule.url_pattern, &final_url) {
            continue;
        }
        match &rule.kind {
            RewriteKind::Redirect { target } if !target.trim().is_empty() => {
                final_url = target.trim().to_owned();
                rewritten = true;
                rewrite_note = Some(format!("Redirect → {final_url}"));
            }
            RewriteKind::SetRequestHeader { name, value } if !name.trim().is_empty() => {
                upsert_header(&mut req_headers, name.trim(), value);
                rewritten = true;
                rewrite_note = Some(format!("Set Req Header {name}"));
            }
            RewriteKind::SetResponseHeader { name, value } if !name.trim().is_empty() => {
                extra_resp_headers.push((name.trim().to_owned(), value.clone()));
                rewritten = true;
                rewrite_note = Some(format!("Set Resp Header {name}"));
            }
            _ => {}
        }
    }

    // 3.5 Interactive Request Breakpoint check
    if let Some(bp_rule) = config
        .breakpoints
        .iter()
        .find(|r| r.matches(&final_method, &final_url, BreakpointPhase::Request))
    {
        let initial_body = decode_preview(&req_body_bytes, None);
        if let Some(decision) = state
            .pause_at_breakpoint(PendingBreakpoint {
                id: 0,
                phase: BreakpointPhase::Request,
                client_ip: peer.client_ip.clone(),
                client_process: peer.client_process.clone(),
                method: final_method.clone(),
                url: final_url.clone(),
                status: None,
                headers: req_headers.clone(),
                body: initial_body,
                matched_rule: bp_rule.url_pattern.clone(),
                created_at_ms: started_at_ms,
            })
            .await
        {
            match decision {
                BreakpointDecision::Continue {
                    method,
                    url,
                    headers,
                    body,
                    ..
                } => {
                    if let Some(m) = method.filter(|s| !s.trim().is_empty()) {
                        final_method = m.trim().to_ascii_uppercase();
                    }
                    if let Some(u) = url.filter(|s| !s.trim().is_empty()) {
                        final_url = u.trim().to_owned();
                    }
                    req_headers = headers;
                    req_body_bytes = body.into_bytes();
                    rewritten = true;
                    rewrite_note = Some(format!("Breakpoint (Req): {}", bp_rule.url_pattern));
                }
                BreakpointDecision::Abort => {
                    let abort_body = b"Request aborted at Vela Breakpoint".to_vec();
                    let resp_headers = vec![CaptureHeader {
                        name: "content-type".into(),
                        value: "text/plain; charset=utf-8".into(),
                    }];
                    state.record(CapturedExchange {
                        id: 0,
                        started_at_ms,
                        local_time,
                        client_ip: peer.client_ip,
                        client_process: peer.client_process,
                        method: final_method,
                        scheme: "https".into(),
                        host,
                        path,
                        url: final_url,
                        status: Some(502),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        request_headers: req_headers,
                        response_headers: resp_headers.clone(),
                        http_version: Some("HTTP/2".into()),
                        request_body: decode_preview(&req_body_bytes, None),
                        response_body: String::from_utf8_lossy(&abort_body).into_owned(),
                        request_bytes: req_body_bytes.len(),
                        response_bytes: abort_body.len(),
                        action: CaptureAction::Dropped,
                        protocol_tag: Some("H2".into()),
                        note: Some("Aborted at request breakpoint".into()),
                        ..CapturedExchange::default()
                    });
                    return build_h2_response(502, &resp_headers, abort_body, Vec::new());
                }
            }
        }
    }

    let mut action = if rewritten {
        CaptureAction::Rewritten
    } else if throttled {
        CaptureAction::Throttled
    } else {
        CaptureAction::Mitm
    };

    // 4. Forward upstream via HTTP/2 (with automatic HTTP/1.1 fallback)
    match forward_upstream_h2_or_h1(
        &state,
        &final_method,
        &final_url,
        &req_headers,
        &req_body_bytes,
    )
    .await
    {
        Ok(upstream) => {
            let mut status_code = upstream.status;
            let mut resp_headers = upstream.headers;
            let resp_trailers = upstream.trailers;
            let mut resp_bytes = upstream.body;

            for (name, value) in extra_resp_headers {
                upsert_header(&mut resp_headers, &name, &value);
            }

            // 4.2 Layer 2 Plugin Response Pipeline (YAML rules, Protobuf JSON-patch, delay_ms)
            let pre_resp_encoding = resp_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.clone());
            let mut original_response_body: Option<String> = None;
            {
                let pre_plain_body = if pre_resp_encoding
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains("gzip"))
                {
                    let mut gz = GzDecoder::new(resp_bytes.as_slice());
                    let mut plain = Vec::new();
                    if gz.read_to_end(&mut plain).is_ok() {
                        plain
                    } else {
                        resp_bytes.clone()
                    }
                } else {
                    resp_bytes.clone()
                };
                let pre_resp_headers = resp_headers.clone();
                let mut res_ctx = ResponseContext {
                    status: status_code,
                    delay_ms: 0,
                    headers: resp_headers.clone(),
                    body: pre_plain_body.clone(),
                    hits: Vec::new(),
                    mutated: false,
                };
                if state
                    .plugins
                    .run_response_pipeline(&plugin_req, &mut res_ctx)
                    .is_ok()
                    && res_ctx.mutated
                {
                    if res_ctx.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(res_ctx.delay_ms)).await;
                    }
                    let body_changed = res_ctx.body != pre_plain_body;
                    status_code = res_ctx.status;
                    resp_headers = res_ctx.headers;
                    resp_headers.retain(|h| {
                        !h.name.eq_ignore_ascii_case("content-encoding")
                            && !h.name.eq_ignore_ascii_case("content-length")
                    });
                    resp_bytes = res_ctx.body;
                    action = CaptureAction::Rewritten;
                    if body_changed {
                        let pre_meta = PayloadMeta::from_response(
                            &final_method,
                            &final_url,
                            &host,
                            &path,
                            &pre_resp_headers,
                        );
                        original_response_body = Some(
                            state
                                .plugins
                                .decode_payload(&pre_meta, &pre_plain_body)
                                .map(|d| d.pretty_text)
                                .unwrap_or_else(|| decode_preview(&pre_plain_body, None)),
                        );
                    }
                    if let Some(last) = res_ctx.hits.last() {
                        rewrite_note = Some(format!(
                            "Rule {}/{}: {}",
                            last.pack, last.rule_id, last.summary
                        ));
                    }
                    matched_rules.extend(res_ctx.hits);
                }
            }

            // 4.5 Interactive Response Breakpoint check
            if let Some(bp_rule) = config
                .breakpoints
                .iter()
                .find(|r| r.matches(&final_method, &final_url, BreakpointPhase::Response))
            {
                let content_encoding = resp_headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                    .map(|h| h.value.as_str());
                let decoded_resp = decode_preview(&resp_bytes, content_encoding);
                if let Some(decision) = state
                    .pause_at_breakpoint(PendingBreakpoint {
                        id: 0,
                        phase: BreakpointPhase::Response,
                        client_ip: peer.client_ip.clone(),
                        client_process: peer.client_process.clone(),
                        method: final_method.clone(),
                        url: final_url.clone(),
                        status: Some(status_code),
                        headers: resp_headers.clone(),
                        body: decoded_resp,
                        matched_rule: bp_rule.url_pattern.clone(),
                        created_at_ms: started_at_ms,
                    })
                    .await
                {
                    match decision {
                        BreakpointDecision::Continue {
                            status,
                            headers,
                            body,
                            ..
                        } => {
                            if let Some(s) = status {
                                status_code = s;
                            }
                            resp_headers = headers;
                            resp_headers
                                .retain(|h| !h.name.eq_ignore_ascii_case("content-encoding"));
                            resp_bytes = body.into_bytes();
                            action = CaptureAction::Rewritten;
                            rewrite_note =
                                Some(format!("Breakpoint (Resp): {}", bp_rule.url_pattern));
                        }
                        BreakpointDecision::Abort => {
                            let abort_body = b"Response aborted at Vela Breakpoint".to_vec();
                            let abort_headers = vec![CaptureHeader {
                                name: "content-type".into(),
                                value: "text/plain; charset=utf-8".into(),
                            }];
                            state.record(CapturedExchange {
                                id: 0,
                                started_at_ms,
                                local_time,
                                client_ip: peer.client_ip,
                                client_process: peer.client_process,
                                method: final_method,
                                scheme: "https".into(),
                                host,
                                path,
                                url: final_url,
                                status: Some(502),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                request_headers: req_headers,
                                response_headers: resp_headers,
                                response_trailers: resp_trailers,
                                http_version: Some("HTTP/2".into()),
                                request_body: decode_preview(&req_body_bytes, None),
                                response_body: String::from_utf8_lossy(&abort_body).into_owned(),
                                request_bytes: req_body_bytes.len(),
                                response_bytes: abort_body.len(),
                                action: CaptureAction::Dropped,
                                protocol_tag: Some("H2".into()),
                                note: Some("Aborted at response breakpoint".into()),
                                ..CapturedExchange::default()
                            });
                            return build_h2_response(502, &abort_headers, abort_body, Vec::new());
                        }
                    }
                }
            }

            let is_image = resp_headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("content-type")
                    && h.value.to_ascii_lowercase().starts_with("image/")
            });
            let is_sse = resp_headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("content-type")
                    && h.value.to_ascii_lowercase().contains("text/event-stream")
            });
            let response_image_base64 = if is_image && resp_bytes.len() <= MAX_CAPTURED_BODY_BYTES {
                Some(encode_base64(&resp_bytes))
            } else {
                None
            };
            let content_encoding = resp_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.as_str());
            let decoded_req_payload = {
                let req_meta = PayloadMeta::from_request(
                    &final_method,
                    &final_url,
                    &host,
                    &path,
                    &req_headers,
                );
                state.plugins.decode_payload(&req_meta, &req_body_bytes)
            };
            let decoded_res_payload = if !is_image {
                let res_meta = PayloadMeta::from_response(
                    &final_method,
                    &final_url,
                    &host,
                    &path,
                    &resp_headers,
                );
                state.plugins.decode_payload(&res_meta, &resp_bytes)
            } else {
                None
            };
            let is_grpc = is_grpc_headers(&req_headers, &resp_headers, &resp_trailers);
            let protocol_tag = decoded_res_payload
                .as_ref()
                .or(decoded_req_payload.as_ref())
                .map(|d| d.protocol.clone())
                .or_else(|| Some(if is_grpc { "gRPC" } else { "H2" }.into()));
            let req_encoding = req_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.as_str());
            let request_body = if decoded_req_payload
                .as_ref()
                .is_some_and(|d| is_binary_decoded(d, &req_body_bytes))
            {
                format!(
                    "<{} binary · {} bytes>",
                    protocol_tag.as_deref().unwrap_or("protobuf"),
                    req_body_bytes.len()
                )
            } else {
                decode_preview(&req_body_bytes, req_encoding)
            };
            let response_body = if is_image {
                format!("<image binary · {} bytes>", resp_bytes.len())
            } else if decoded_res_payload
                .as_ref()
                .is_some_and(|d| is_binary_decoded(d, &resp_bytes))
            {
                format!(
                    "<{} binary · {} bytes>",
                    protocol_tag.as_deref().unwrap_or("protobuf"),
                    resp_bytes.len()
                )
            } else {
                decode_preview(&resp_bytes, content_encoding)
            };
            let (decoded_by, decoded_by_id) = extract_decode_attribution(
                decoded_req_payload.as_ref(),
                decoded_res_payload.as_ref(),
            );
            let frames = if is_sse {
                parse_sse_frames(&response_body)
            } else {
                Vec::new()
            };
            let response_for_client = build_h2_response(
                status_code,
                &resp_headers,
                resp_bytes.clone(),
                resp_trailers.clone(),
            );
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: peer.client_ip,
                client_process: peer.client_process,
                method: final_method,
                scheme: "https".into(),
                host,
                path,
                url: final_url.clone(),
                status: Some(status_code),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: req_headers,
                response_headers: resp_headers,
                response_trailers: resp_trailers,
                http_version: Some("HTTP/2".into()),
                request_body,
                response_body,
                request_bytes: req_body_bytes.len(),
                response_bytes: resp_bytes.len(),
                action,
                stream_kind: if is_sse {
                    StreamKind::Sse
                } else {
                    StreamKind::None
                },
                frames,
                response_image_base64,
                matched_rules,
                original_url: (final_url != original_url_before).then_some(original_url_before),
                original_request_body: original_req_body_opt,
                original_response_body,
                protocol_tag,
                decoded_request_body: decoded_req_payload.as_ref().map(|d| d.pretty_text.clone()),
                decoded_request_type: decoded_req_payload.and_then(|d| d.message_type),
                decoded_response_body: decoded_res_payload.as_ref().map(|d| d.pretty_text.clone()),
                decoded_response_type: decoded_res_payload.and_then(|d| d.message_type),
                decoded_by,
                decoded_by_id,
                note: rewrite_note,
            });
            response_for_client
        }
        Err(err) => {
            let msg = format!("Vela capture H2 upstream error: {err}").into_bytes();
            let mut resp_headers = vec![CaptureHeader {
                name: "content-type".into(),
                value: "text/plain; charset=utf-8".into(),
            }];
            for (name, value) in extra_resp_headers {
                upsert_header(&mut resp_headers, &name, &value);
            }
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: peer.client_ip,
                client_process: peer.client_process,
                method: final_method,
                scheme: "https".into(),
                host,
                path,
                url: final_url,
                status: Some(502),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: req_headers,
                response_headers: resp_headers.clone(),
                http_version: Some("HTTP/2".into()),
                request_body: decode_preview(&req_body_bytes, None),
                response_body: String::from_utf8_lossy(&msg).into_owned(),
                request_bytes: req_body_bytes.len(),
                response_bytes: msg.len(),
                action,
                matched_rules,
                protocol_tag: Some("H2".into()),
                note: rewrite_note.or(Some(err)),
                ..CapturedExchange::default()
            });
            build_h2_response(502, &resp_headers, msg, Vec::new())
        }
    }
}

struct HttpExchangeInput<'a> {
    client_ip: &'a str,
    client_process: Option<&'a str>,
    scheme: &'a str,
    method: String,
    host: String,
    path: String,
    url: String,
    headers: Vec<CaptureHeader>,
    body: Vec<u8>,
    default_action: CaptureAction,
    close_connection: bool,
}

async fn execute_http_exchange<S: AsyncWrite + Unpin>(
    writer: &mut S,
    input: HttpExchangeInput<'_>,
    state: &Arc<SharedState>,
) -> Result<bool, VelaError> {
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();
    let config = state.config.read().map(|c| c.clone()).unwrap_or_default();

    // 1. Network throttle: latency + simulated packet drop
    let throttled = config.throttle.applies_to(input.client_ip);
    if throttled {
        if config.throttle.latency_ms > 0 {
            tokio::time::sleep(Duration::from_millis(config.throttle.latency_ms)).await;
        }
        if should_drop(started_at_ms, config.throttle.packet_loss_pct) {
            let body = b"Vela simulated packet drop (network throttling enabled)";
            write_http_response(
                writer,
                503,
                &[CaptureHeader {
                    name: "Content-Type".into(),
                    value: "text/plain; charset=utf-8".into(),
                }],
                body,
                0,
                input.close_connection,
            )
            .await?;
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: input.client_ip.to_owned(),
                client_process: input.client_process.map(str::to_owned),
                method: input.method,
                scheme: input.scheme.to_owned(),
                host: input.host,
                path: input.path,
                url: input.url,
                status: Some(503),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: input.headers,
                response_headers: Vec::new(),
                request_body: decode_preview(&input.body, None),
                response_body: String::from_utf8_lossy(body).into_owned(),
                request_bytes: input.body.len(),
                response_bytes: body.len(),
                action: CaptureAction::Dropped,
                stream_kind: StreamKind::None,
                frames: Vec::new(),
                response_image_base64: None,
                note: Some("Simulated packet drop".into()),
                ..CapturedExchange::default()
            });
            return Ok(false);
        }
    }

    // 1.5 Layer 2 Plugin Request Pipeline (Declarative YAML Rule Packs + custom hooks)
    let original_url_before = input.url.clone();
    let pre_req_bytes = input.body.clone();
    let pre_req_headers = input.headers.clone();
    let mut plugin_req = RequestContext {
        method: input.method.clone(),
        url: input.url.clone(),
        original_url: None,
        host: input.host.clone(),
        path: input.path.clone(),
        client_ip: input.client_ip.to_owned(),
        client_process: input.client_process.map(str::to_owned),
        headers: input.headers.clone(),
        body: input.body.clone(),
        hits: Vec::new(),
        mutated: false,
    };
    let _ = state.plugins.run_request_pipeline(&mut plugin_req);
    let original_req_body_opt = if plugin_req.mutated && plugin_req.body != pre_req_bytes {
        let pre_meta = PayloadMeta::from_request(
            &input.method,
            &original_url_before,
            &input.host,
            &input.path,
            &pre_req_headers,
        );
        Some(
            state
                .plugins
                .decode_payload(&pre_meta, &pre_req_bytes)
                .map(|d| d.pretty_text)
                .unwrap_or_else(|| decode_preview(&pre_req_bytes, None)),
        )
    } else {
        None
    };
    let mut matched_rules: Vec<RuleHitRecord> = plugin_req.hits.clone();

    // 1.8 Layer 2 Plugin Short-Circuit Mock (YAML Rule Pack Mock with delay_ms & body_file)
    if let Ok(Some(plugin_mock)) = state.plugins.run_mock_pipeline(&plugin_req) {
        if plugin_mock.delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(plugin_mock.delay_ms)).await;
        }
        let mut resp_headers = plugin_mock.headers;
        upsert_header(
            &mut resp_headers,
            "X-Vela-Mock",
            &format!("{}:{}", plugin_mock.hit.pack, plugin_mock.hit.rule_id),
        );
        write_http_response(
            writer,
            plugin_mock.status,
            &resp_headers,
            &plugin_mock.body,
            if throttled {
                config.throttle.bandwidth_kbps
            } else {
                0
            },
            input.close_connection,
        )
        .await?;
        let mock_note = format!(
            "Rule Mock · {}/{} ({})",
            plugin_mock.hit.pack, plugin_mock.hit.rule_id, plugin_mock.hit.summary
        );
        matched_rules.push(plugin_mock.hit);
        let req_meta = PayloadMeta::from_request(
            &plugin_req.method,
            &plugin_req.url,
            &plugin_req.host,
            &plugin_req.path,
            &plugin_req.headers,
        );
        let req_decoded = state.plugins.decode_payload(&req_meta, &plugin_req.body);
        state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: input.client_ip.to_owned(),
            client_process: input.client_process.map(str::to_owned),
            method: plugin_req.method,
            scheme: input.scheme.to_owned(),
            host: plugin_req.host,
            path: plugin_req.path,
            url: plugin_req.url.clone(),
            status: Some(plugin_mock.status),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: plugin_req.headers,
            response_headers: resp_headers,
            request_body: decode_preview(&plugin_req.body, None),
            response_body: decode_preview(&plugin_mock.body, None),
            request_bytes: plugin_req.body.len(),
            response_bytes: plugin_mock.body.len(),
            action: CaptureAction::Mocked,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            matched_rules,
            original_url: (plugin_req.url != original_url_before).then_some(original_url_before),
            original_request_body: original_req_body_opt,
            protocol_tag: req_decoded.as_ref().map(|d| d.protocol.clone()),
            decoded_request_body: req_decoded.as_ref().map(|d| d.pretty_text.clone()),
            decoded_request_type: req_decoded.and_then(|d| d.message_type),
            note: Some(mock_note),
            ..CapturedExchange::default()
        });
        return Ok(false);
    }

    // 2. Legacy Map Local / Mock Response check
    if let Some(mock) = config
        .mock_rules
        .iter()
        .find(|rule| rule.enabled && glob_match(&rule.url_pattern, &plugin_req.url))
    {
        let resp_headers = vec![
            CaptureHeader {
                name: "Content-Type".into(),
                value: if mock.content_type.trim().is_empty() {
                    "application/json; charset=utf-8".into()
                } else {
                    mock.content_type.clone()
                },
            },
            CaptureHeader {
                name: "X-Vela-Mock".into(),
                value: mock.url_pattern.clone(),
            },
        ];
        let body_bytes = mock.body.as_bytes();
        write_http_response(
            writer,
            mock.status_code,
            &resp_headers,
            body_bytes,
            if throttled {
                config.throttle.bandwidth_kbps
            } else {
                0
            },
            input.close_connection,
        )
        .await?;
        state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: input.client_ip.to_owned(),
            client_process: input.client_process.map(str::to_owned),
            method: plugin_req.method,
            scheme: input.scheme.to_owned(),
            host: plugin_req.host,
            path: plugin_req.path,
            url: plugin_req.url,
            status: Some(mock.status_code),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: plugin_req.headers,
            response_headers: resp_headers,
            request_body: decode_preview(&plugin_req.body, None),
            response_body: truncate_str(&mock.body),
            request_bytes: plugin_req.body.len(),
            response_bytes: body_bytes.len(),
            action: CaptureAction::Mocked,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            matched_rules,
            note: Some(format!("Map Local: {}", mock.url_pattern)),
            ..CapturedExchange::default()
        });
        return Ok(false);
    }

    // 3. Apply Rewrite rules (URL redirect / request headers / response headers)
    let mut final_method = plugin_req.method.clone();
    let mut final_url = plugin_req.url.clone();
    let mut req_headers = plugin_req.headers.clone();
    let mut req_body_bytes = plugin_req.body.clone();
    let mut extra_resp_headers: Vec<(String, String)> = Vec::new();
    let mut rewritten = plugin_req.mutated;
    let mut rewrite_note = matched_rules
        .last()
        .map(|h| format!("Rule {}/{}: {}", h.pack, h.rule_id, h.summary));

    for rule in &config.rewrite_rules {
        if !rule.enabled || !glob_match(&rule.url_pattern, &final_url) {
            continue;
        }
        match &rule.kind {
            RewriteKind::Redirect { target } if !target.trim().is_empty() => {
                final_url = target.trim().to_owned();
                rewritten = true;
                rewrite_note = Some(format!("Redirect → {final_url}"));
            }
            RewriteKind::SetRequestHeader { name, value } if !name.trim().is_empty() => {
                upsert_header(&mut req_headers, name.trim(), value);
                rewritten = true;
                rewrite_note = Some(format!("Set Req Header {name}"));
            }
            RewriteKind::SetResponseHeader { name, value } if !name.trim().is_empty() => {
                extra_resp_headers.push((name.trim().to_owned(), value.clone()));
                rewritten = true;
                rewrite_note = Some(format!("Set Resp Header {name}"));
            }
            _ => {}
        }
    }

    // 3.5 Interactive Request Breakpoint check
    if let Some(bp_rule) = config
        .breakpoints
        .iter()
        .find(|r| r.matches(&final_method, &final_url, BreakpointPhase::Request))
    {
        let initial_body = decode_preview(&req_body_bytes, None);
        if let Some(decision) = state
            .pause_at_breakpoint(PendingBreakpoint {
                id: 0,
                phase: BreakpointPhase::Request,
                client_ip: input.client_ip.to_owned(),
                client_process: input.client_process.map(str::to_owned),
                method: final_method.clone(),
                url: final_url.clone(),
                status: None,
                headers: req_headers.clone(),
                body: initial_body,
                matched_rule: bp_rule.url_pattern.clone(),
                created_at_ms: started_at_ms,
            })
            .await
        {
            match decision {
                BreakpointDecision::Continue {
                    method,
                    url,
                    headers,
                    body,
                    ..
                } => {
                    if let Some(m) = method.filter(|s| !s.trim().is_empty()) {
                        final_method = m.trim().to_ascii_uppercase();
                    }
                    if let Some(u) = url.filter(|s| !s.trim().is_empty()) {
                        final_url = u.trim().to_owned();
                    }
                    req_headers = headers;
                    req_body_bytes = body.into_bytes();
                    rewritten = true;
                    rewrite_note = Some(format!("Breakpoint (Req): {}", bp_rule.url_pattern));
                }
                BreakpointDecision::Abort => {
                    let body = b"Request aborted at Vela Breakpoint";
                    write_http_response(
                        writer,
                        502,
                        &[CaptureHeader {
                            name: "Content-Type".into(),
                            value: "text/plain; charset=utf-8".into(),
                        }],
                        body,
                        0,
                        input.close_connection,
                    )
                    .await?;
                    state.record(CapturedExchange {
                        id: 0,
                        started_at_ms,
                        local_time,
                        client_ip: input.client_ip.to_owned(),
                        client_process: input.client_process.map(str::to_owned),
                        method: final_method,
                        scheme: input.scheme.to_owned(),
                        host: input.host,
                        path: input.path,
                        url: final_url,
                        status: Some(502),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        request_headers: req_headers,
                        response_headers: Vec::new(),
                        request_body: decode_preview(&req_body_bytes, None),
                        response_body: String::from_utf8_lossy(body).into_owned(),
                        request_bytes: req_body_bytes.len(),
                        response_bytes: body.len(),
                        action: CaptureAction::Dropped,
                        stream_kind: StreamKind::None,
                        frames: Vec::new(),
                        response_image_base64: None,
                        note: Some("Aborted at request breakpoint".into()),
                        ..CapturedExchange::default()
                    });
                    return Ok(false);
                }
            }
        }
    }

    // 4. Forward upstream via Mihomo mixed port (so all Mihomo rules apply!)
    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let mut client_builder = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15));
    if upstream_port != 0
        && let Ok(proxy) = reqwest::Proxy::all(format!("http://127.0.0.1:{upstream_port}"))
    {
        client_builder = client_builder.proxy(proxy);
    }
    let client = client_builder.build().map_err(|_| VelaError::Transport)?;
    let req_method =
        reqwest::Method::from_bytes(final_method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req_builder = client.request(req_method, &final_url);
    for header in &req_headers {
        let lower = header.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "connection" | "proxy-connection" | "content-length" | "transfer-encoding"
        ) {
            continue;
        }
        req_builder = req_builder.header(&header.name, &header.value);
    }
    if !req_body_bytes.is_empty() {
        req_builder = req_builder.body(req_body_bytes.clone());
    }

    let request_body = {
        let req_encoding = req_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
            .map(|h| h.value.as_str());
        decode_preview(&req_body_bytes, req_encoding)
    };
    let mut action = if rewritten {
        CaptureAction::Rewritten
    } else if throttled {
        CaptureAction::Throttled
    } else {
        input.default_action
    };

    match req_builder.send().await {
        Ok(mut resp) => {
            let mut status_code = resp.status().as_u16();
            let mut resp_headers = Vec::new();
            for (k, v) in resp.headers() {
                if let Ok(val) = v.to_str() {
                    resp_headers.push(CaptureHeader {
                        name: k.as_str().to_owned(),
                        value: val.to_owned(),
                    });
                }
            }
            for (name, value) in extra_resp_headers {
                upsert_header(&mut resp_headers, &name, &value);
            }

            let is_sse = resp_headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("content-type")
                    && h.value.to_ascii_lowercase().contains("text/event-stream")
            });

            if is_sse {
                write_chunked_response_head(writer, status_code, &resp_headers).await?;
                let mut total_bytes = 0usize;
                let mut raw_text = String::new();
                let mut pending = String::new();
                let mut frames: Vec<StreamFrame> = Vec::new();
                while let Ok(Some(chunk)) = resp.chunk().await {
                    if chunk.is_empty() {
                        continue;
                    }
                    total_bytes = total_bytes.saturating_add(chunk.len());
                    write_chunked_piece(writer, &chunk).await?;
                    let piece = String::from_utf8_lossy(&chunk);
                    if raw_text.len() < MAX_CAPTURED_BODY_BYTES {
                        raw_text.push_str(&piece);
                    }
                    pending.push_str(&piece.replace("\r\n", "\n"));
                    while let Some(pos) = pending.find("\n\n") {
                        let block = pending[..pos].to_owned();
                        pending.drain(..pos + 2);
                        if frames.len() < MAX_CAPTURED_FRAMES {
                            let mut parsed = parse_sse_frames(&block);
                            for mut frame in parsed.drain(..) {
                                frame.seq = (frames.len() + 1) as u64;
                                frame.offset_ms = start.elapsed().as_millis() as u64;
                                frames.push(frame);
                                if frames.len() >= MAX_CAPTURED_FRAMES {
                                    break;
                                }
                            }
                        }
                    }
                }
                if !pending.trim().is_empty() && frames.len() < MAX_CAPTURED_FRAMES {
                    for mut frame in parse_sse_frames(&pending) {
                        frame.seq = (frames.len() + 1) as u64;
                        frame.offset_ms = start.elapsed().as_millis() as u64;
                        frames.push(frame);
                        if frames.len() >= MAX_CAPTURED_FRAMES {
                            break;
                        }
                    }
                }
                let _ = write_chunked_end(writer).await;
                let note =
                    rewrite_note.or_else(|| Some(format!("SSE stream · {} events", frames.len())));
                state.record(CapturedExchange {
                    id: 0,
                    started_at_ms,
                    local_time,
                    client_ip: input.client_ip.to_owned(),
                    client_process: input.client_process.map(str::to_owned),
                    method: final_method,
                    scheme: input.scheme.to_owned(),
                    host: input.host,
                    path: input.path,
                    url: final_url,
                    status: Some(status_code),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    request_headers: req_headers,
                    response_headers: resp_headers,
                    request_body,
                    response_body: truncate_str(&raw_text),
                    request_bytes: req_body_bytes.len(),
                    response_bytes: total_bytes,
                    action,
                    stream_kind: StreamKind::Sse,
                    frames,
                    response_image_base64: None,
                    matched_rules,
                    note,
                    ..CapturedExchange::default()
                });
                return Ok(true);
            }

            let mut resp_bytes = resp.bytes().await.unwrap_or_default().to_vec();

            // 4.2 Layer 2 Plugin Response Pipeline (Declarative YAML Rule Packs & Protobuf JSON-Patch Rewrite)
            let pre_resp_encoding = resp_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.clone());
            let mut original_response_body: Option<String> = None;
            {
                let pre_plain_body = if pre_resp_encoding
                    .as_deref()
                    .is_some_and(|e| e.to_ascii_lowercase().contains("gzip"))
                {
                    let mut gz = GzDecoder::new(resp_bytes.as_slice());
                    let mut plain = Vec::new();
                    if gz.read_to_end(&mut plain).is_ok() {
                        plain
                    } else {
                        resp_bytes.clone()
                    }
                } else {
                    resp_bytes.clone()
                };
                let pre_resp_headers = resp_headers.clone();
                let mut res_ctx = ResponseContext {
                    status: status_code,
                    delay_ms: 0,
                    headers: resp_headers.clone(),
                    body: pre_plain_body.clone(),
                    hits: Vec::new(),
                    mutated: false,
                };
                if state
                    .plugins
                    .run_response_pipeline(&plugin_req, &mut res_ctx)
                    .is_ok()
                    && res_ctx.mutated
                {
                    if res_ctx.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(res_ctx.delay_ms)).await;
                    }
                    let body_changed = res_ctx.body != pre_plain_body;
                    status_code = res_ctx.status;
                    resp_headers = res_ctx.headers;
                    resp_headers.retain(|h| {
                        !h.name.eq_ignore_ascii_case("content-encoding")
                            && !h.name.eq_ignore_ascii_case("content-length")
                    });
                    resp_bytes = res_ctx.body;
                    action = CaptureAction::Rewritten;
                    if body_changed {
                        let pre_meta = PayloadMeta::from_response(
                            &final_method,
                            &final_url,
                            &input.host,
                            &input.path,
                            &pre_resp_headers,
                        );
                        original_response_body = Some(
                            state
                                .plugins
                                .decode_payload(&pre_meta, &pre_plain_body)
                                .map(|d| d.pretty_text)
                                .unwrap_or_else(|| decode_preview(&pre_plain_body, None)),
                        );
                    }
                    if let Some(last) = res_ctx.hits.last() {
                        rewrite_note = Some(format!(
                            "Rule {}/{}: {}",
                            last.pack, last.rule_id, last.summary
                        ));
                    }
                    matched_rules.extend(res_ctx.hits);
                }
            }

            // 4.5 Interactive Response Breakpoint check
            if let Some(bp_rule) = config
                .breakpoints
                .iter()
                .find(|r| r.matches(&final_method, &final_url, BreakpointPhase::Response))
            {
                let content_encoding = resp_headers
                    .iter()
                    .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                    .map(|h| h.value.as_str());
                let decoded_resp = decode_preview(&resp_bytes, content_encoding);
                if let Some(decision) = state
                    .pause_at_breakpoint(PendingBreakpoint {
                        id: 0,
                        phase: BreakpointPhase::Response,
                        client_ip: input.client_ip.to_owned(),
                        client_process: input.client_process.map(str::to_owned),
                        method: final_method.clone(),
                        url: final_url.clone(),
                        status: Some(status_code),
                        headers: resp_headers.clone(),
                        body: decoded_resp,
                        matched_rule: bp_rule.url_pattern.clone(),
                        created_at_ms: started_at_ms,
                    })
                    .await
                {
                    match decision {
                        BreakpointDecision::Continue {
                            status,
                            headers,
                            body,
                            ..
                        } => {
                            if let Some(s) = status {
                                status_code = s;
                            }
                            resp_headers = headers;
                            resp_headers
                                .retain(|h| !h.name.eq_ignore_ascii_case("content-encoding"));
                            resp_bytes = body.into_bytes();
                            action = CaptureAction::Rewritten;
                            rewrite_note =
                                Some(format!("Breakpoint (Resp): {}", bp_rule.url_pattern));
                        }
                        BreakpointDecision::Abort => {
                            let body = b"Response aborted at Vela Breakpoint";
                            write_http_response(
                                writer,
                                502,
                                &[CaptureHeader {
                                    name: "Content-Type".into(),
                                    value: "text/plain; charset=utf-8".into(),
                                }],
                                body,
                                0,
                                input.close_connection,
                            )
                            .await?;
                            state.record(CapturedExchange {
                                id: 0,
                                started_at_ms,
                                local_time,
                                client_ip: input.client_ip.to_owned(),
                                client_process: input.client_process.map(str::to_owned),
                                method: final_method,
                                scheme: input.scheme.to_owned(),
                                host: input.host,
                                path: input.path,
                                url: final_url,
                                status: Some(502),
                                elapsed_ms: start.elapsed().as_millis() as u64,
                                request_headers: req_headers,
                                response_headers: resp_headers,
                                request_body,
                                response_body: String::from_utf8_lossy(body).into_owned(),
                                request_bytes: req_body_bytes.len(),
                                response_bytes: body.len(),
                                action: CaptureAction::Dropped,
                                stream_kind: StreamKind::None,
                                frames: Vec::new(),
                                response_image_base64: None,
                                note: Some("Aborted at response breakpoint".into()),
                                ..CapturedExchange::default()
                            });
                            return Ok(false);
                        }
                    }
                }
            }

            write_http_response(
                writer,
                status_code,
                &resp_headers,
                &resp_bytes,
                if throttled {
                    config.throttle.bandwidth_kbps
                } else {
                    0
                },
                input.close_connection,
            )
            .await?;
            let is_image = resp_headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("content-type")
                    && h.value.to_ascii_lowercase().starts_with("image/")
            });
            let response_image_base64 = if is_image && resp_bytes.len() <= MAX_CAPTURED_BODY_BYTES {
                Some(encode_base64(&resp_bytes))
            } else {
                None
            };
            let content_encoding = resp_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
                .map(|h| h.value.as_str());
            let decoded_req_payload = {
                let req_meta = PayloadMeta::from_request(
                    &final_method,
                    &final_url,
                    &input.host,
                    &input.path,
                    &req_headers,
                );
                state.plugins.decode_payload(&req_meta, &req_body_bytes)
            };
            let decoded_res_payload = if !is_image {
                let res_meta = PayloadMeta::from_response(
                    &final_method,
                    &final_url,
                    &input.host,
                    &input.path,
                    &resp_headers,
                );
                state.plugins.decode_payload(&res_meta, &resp_bytes)
            } else {
                None
            };
            let protocol_tag = decoded_res_payload
                .as_ref()
                .or(decoded_req_payload.as_ref())
                .map(|d| d.protocol.clone());
            let (decoded_by, decoded_by_id) = extract_decode_attribution(
                decoded_req_payload.as_ref(),
                decoded_res_payload.as_ref(),
            );
            let response_body = if is_image {
                format!("<image binary · {} bytes>", resp_bytes.len())
            } else if decoded_res_payload
                .as_ref()
                .is_some_and(|d| is_binary_decoded(d, &resp_bytes))
            {
                format!(
                    "<{} binary · {} bytes>",
                    protocol_tag.as_deref().unwrap_or("protobuf"),
                    resp_bytes.len()
                )
            } else {
                decode_preview(&resp_bytes, content_encoding)
            };
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: input.client_ip.to_owned(),
                client_process: input.client_process.map(str::to_owned),
                method: final_method,
                scheme: input.scheme.to_owned(),
                host: input.host,
                path: input.path,
                url: final_url.clone(),
                status: Some(status_code),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: req_headers,
                response_headers: resp_headers,
                response_trailers: Vec::new(),
                http_version: Some("HTTP/1.1".into()),
                request_body,
                response_body,
                request_bytes: req_body_bytes.len(),
                response_bytes: resp_bytes.len(),
                action,
                stream_kind: StreamKind::None,
                frames: Vec::new(),
                response_image_base64,
                matched_rules,
                original_url: (final_url != original_url_before).then_some(original_url_before),
                original_request_body: original_req_body_opt,
                original_response_body,
                protocol_tag,
                decoded_request_body: decoded_req_payload.as_ref().map(|d| d.pretty_text.clone()),
                decoded_request_type: decoded_req_payload.and_then(|d| d.message_type),
                decoded_response_body: decoded_res_payload.as_ref().map(|d| d.pretty_text.clone()),
                decoded_response_type: decoded_res_payload.and_then(|d| d.message_type),
                decoded_by,
                decoded_by_id,
                note: rewrite_note,
            });
            Ok(false)
        }
        Err(err) => {
            let msg = format!("Vela capture upstream error: {err}").into_bytes();
            let mut resp_headers = vec![CaptureHeader {
                name: "Content-Type".into(),
                value: "text/plain; charset=utf-8".into(),
            }];
            for (name, value) in extra_resp_headers {
                upsert_header(&mut resp_headers, &name, &value);
            }
            write_http_response(writer, 502, &resp_headers, &msg, 0, input.close_connection)
                .await?;
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: input.client_ip.to_owned(),
                client_process: input.client_process.map(str::to_owned),
                method: final_method,
                scheme: input.scheme.to_owned(),
                host: input.host,
                path: input.path,
                url: final_url,
                status: Some(502),
                elapsed_ms: start.elapsed().as_millis() as u64,
                request_headers: req_headers,
                response_headers: resp_headers,
                request_body,
                response_body: String::from_utf8_lossy(&msg).into_owned(),
                request_bytes: req_body_bytes.len(),
                response_bytes: msg.len(),
                action,
                stream_kind: StreamKind::None,
                frames: Vec::new(),
                response_image_base64: None,
                matched_rules,
                note: rewrite_note,
                ..CapturedExchange::default()
            });
            Ok(false)
        }
    }
}

async fn handle_raw_tunnel(
    mut client: TcpStream,
    client_ip: &str,
    client_process: Option<String>,
    host: &str,
    port: u16,
    state: Arc<SharedState>,
) -> Result<(), VelaError> {
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();
    let config = state.config.read().map(|c| c.clone()).unwrap_or_default();
    let throttled = config.throttle.applies_to(client_ip);
    if throttled && config.throttle.latency_ms > 0 {
        tokio::time::sleep(Duration::from_millis(config.throttle.latency_ms)).await;
    }

    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let mut upstream = if upstream_port != 0 {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, upstream_port))
            .await
            .map_err(|_| VelaError::Transport)?;
        let req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
        s.write_all(req.as_bytes())
            .await
            .map_err(|_| VelaError::Transport)?;
        let mut buf = [0u8; 1024];
        let n = s.read(&mut buf).await.map_err(|_| VelaError::Transport)?;
        let header = String::from_utf8_lossy(&buf[..n]);
        if !header.contains("200") {
            return Err(VelaError::Transport);
        }
        s
    } else {
        TcpStream::connect((host, port))
            .await
            .map_err(|_| VelaError::Transport)?
    };

    let (tx_bytes, rx_bytes) = tokio::io::copy_bidirectional(&mut client, &mut upstream)
        .await
        .unwrap_or((0, 0));

    state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: client_ip.to_owned(),
        client_process,
        method: "CONNECT".into(),
        scheme: "https".into(),
        host: host.to_owned(),
        path: format!(":{port}"),
        url: format!("https://{host}:{port}"),
        status: Some(200),
        elapsed_ms: start.elapsed().as_millis() as u64,
        request_headers: Vec::new(),
        response_headers: Vec::new(),
        request_body: String::new(),
        response_body: String::new(),
        request_bytes: tx_bytes as usize,
        response_bytes: rx_bytes as usize,
        action: if throttled {
            CaptureAction::Throttled
        } else {
            CaptureAction::Tunnel
        },
        stream_kind: StreamKind::None,
        frames: Vec::new(),
        response_image_base64: None,
        note: Some("TLS passthrough (add host to MITM allowlist to inspect body)".into()),
        ..CapturedExchange::default()
    });
    Ok(())
}

fn is_websocket_upgrade(headers: &[CaptureHeader]) -> bool {
    headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("upgrade") && h.value.eq_ignore_ascii_case("websocket")
    })
}

async fn write_chunked_response_head<S: AsyncWrite + Unpin>(
    writer: &mut S,
    status: u16,
    headers: &[CaptureHeader],
) -> Result<(), VelaError> {
    let mut out = format!("HTTP/1.1 {status} OK\r\n");
    for h in headers {
        let lower = h.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "content-length" | "transfer-encoding" | "connection"
        ) {
            continue;
        }
        out.push_str(&format!("{}: {}\r\n", h.name, h.value));
    }
    out.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
    writer
        .write_all(out.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    writer.flush().await.map_err(|_| VelaError::Transport)
}

async fn write_chunked_piece<S: AsyncWrite + Unpin>(
    writer: &mut S,
    chunk: &[u8],
) -> Result<(), VelaError> {
    let prefix = format!("{:x}\r\n", chunk.len());
    writer
        .write_all(prefix.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    writer
        .write_all(chunk)
        .await
        .map_err(|_| VelaError::Transport)?;
    writer
        .write_all(b"\r\n")
        .await
        .map_err(|_| VelaError::Transport)?;
    writer.flush().await.map_err(|_| VelaError::Transport)
}

async fn write_chunked_end<S: AsyncWrite + Unpin>(writer: &mut S) -> Result<(), VelaError> {
    writer
        .write_all(b"0\r\n\r\n")
        .await
        .map_err(|_| VelaError::Transport)?;
    writer.flush().await.map_err(|_| VelaError::Transport)
}

struct WsUpgradeInput<'a> {
    client_ip: &'a str,
    client_process: Option<String>,
    use_tls: bool,
    host: String,
    port: u16,
    path: String,
    method: String,
    headers: Vec<CaptureHeader>,
}

async fn handle_websocket_exchange<S>(
    client_stream: S,
    input: WsUpgradeInput<'_>,
    state: Arc<SharedState>,
) -> Result<(), VelaError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();
    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let tcp = if upstream_port != 0 {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, upstream_port))
            .await
            .map_err(|_| VelaError::Transport)?;
        let req = format!(
            "CONNECT {}:{} HTTP/1.1\r\nHost: {}:{}\r\n\r\n",
            input.host, input.port, input.host, input.port
        );
        s.write_all(req.as_bytes())
            .await
            .map_err(|_| VelaError::Transport)?;
        let mut buf = [0u8; 1024];
        let n = s.read(&mut buf).await.map_err(|_| VelaError::Transport)?;
        if !String::from_utf8_lossy(&buf[..n]).contains("200") {
            return Err(VelaError::Transport);
        }
        s
    } else {
        TcpStream::connect((input.host.as_str(), input.port))
            .await
            .map_err(|_| VelaError::Transport)?
    };

    if input.use_tls {
        let connector = native_tls::TlsConnector::new().map_err(|_| VelaError::Transport)?;
        let tls_connector = tokio_native_tls::TlsConnector::from(connector);
        let upstream = tls_connector
            .connect(&input.host, tcp)
            .await
            .map_err(|_| VelaError::Transport)?;
        proxy_websocket_streams(
            client_stream,
            upstream,
            input,
            start,
            started_at_ms,
            local_time,
            state,
        )
        .await
    } else {
        proxy_websocket_streams(
            client_stream,
            tcp,
            input,
            start,
            started_at_ms,
            local_time,
            state,
        )
        .await
    }
}

async fn proxy_websocket_streams<C, U>(
    mut client: C,
    mut upstream: U,
    input: WsUpgradeInput<'_>,
    start: Instant,
    started_at_ms: i64,
    local_time: String,
    state: Arc<SharedState>,
) -> Result<(), VelaError>
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let mut req_head = format!("{} {} HTTP/1.1\r\n", input.method, input.path);
    for h in &input.headers {
        req_head.push_str(&format!("{}: {}\r\n", h.name, h.value));
    }
    req_head.push_str("\r\n");
    upstream
        .write_all(req_head.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    upstream.flush().await.map_err(|_| VelaError::Transport)?;

    let mut up_reader = BufReader::new(upstream);
    let mut status_line = String::new();
    let n = up_reader
        .read_line(&mut status_line)
        .await
        .map_err(|_| VelaError::Transport)?;
    if n == 0 {
        return Err(VelaError::Transport);
    }
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(101);
    let resp_headers = read_headers(&mut up_reader).await?;

    let mut resp_head = status_line;
    for h in &resp_headers {
        resp_head.push_str(&format!("{}: {}\r\n", h.name, h.value));
    }
    resp_head.push_str("\r\n");
    client
        .write_all(resp_head.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    client.flush().await.map_err(|_| VelaError::Transport)?;

    let leftover = up_reader.buffer().to_vec();
    let upstream = up_reader.into_inner();
    if !leftover.is_empty() {
        let _ = client.write_all(&leftover).await;
    }

    let frames: Arc<Mutex<Vec<StreamFrame>>> = Arc::new(Mutex::new(Vec::new()));
    let (mut c_read, mut c_write) = tokio::io::split(client);
    let (mut u_read, mut u_write) = tokio::io::split(upstream);

    let frames_out = frames.clone();
    let c2u = async move {
        let mut decoder = WsFrameDecoder::default();
        let mut buf = [0u8; 8192];
        let mut total = 0usize;
        while let Ok(n) = c_read.read(&mut buf).await {
            if n == 0 {
                break;
            }
            total = total.saturating_add(n);
            if u_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
            decoder.push(&buf[..n], FrameDirection::Outbound, start, &frames_out);
        }
        let _ = u_write.shutdown().await;
        total
    };

    let frames_in = frames.clone();
    let u2c = async move {
        let mut decoder = WsFrameDecoder::default();
        if !leftover.is_empty() {
            decoder.push(&leftover, FrameDirection::Inbound, start, &frames_in);
        }
        let mut buf = [0u8; 8192];
        let mut total = leftover.len();
        while let Ok(n) = u_read.read(&mut buf).await {
            if n == 0 {
                break;
            }
            total = total.saturating_add(n);
            if c_write.write_all(&buf[..n]).await.is_err() {
                break;
            }
            decoder.push(&buf[..n], FrameDirection::Inbound, start, &frames_in);
        }
        let _ = c_write.shutdown().await;
        total
    };

    let (tx_bytes, rx_bytes) = tokio::join!(c2u, u2c);
    let captured_frames = frames.lock().map(|list| list.clone()).unwrap_or_default();
    let scheme = if input.use_tls { "wss" } else { "ws" };
    let default_port = if input.use_tls { 443 } else { 80 };
    let host_port = if input.port == default_port {
        input.host.clone()
    } else {
        format!("{}:{}", input.host, input.port)
    };
    let url = format!("{scheme}://{host_port}{}", input.path);
    let summary_body = captured_frames
        .iter()
        .take(20)
        .map(|f| format!("{} [{}] {}", f.direction.arrow(), f.opcode, f.payload))
        .collect::<Vec<_>>()
        .join("\n");
    let frame_count = captured_frames.len();
    state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: input.client_ip.to_owned(),
        client_process: input.client_process,
        method: input.method,
        scheme: scheme.into(),
        host: input.host,
        path: input.path,
        url,
        status: Some(status_code),
        elapsed_ms: start.elapsed().as_millis() as u64,
        request_headers: input.headers,
        response_headers: resp_headers,
        request_body: String::new(),
        response_body: truncate_str(&summary_body),
        request_bytes: tx_bytes,
        response_bytes: rx_bytes,
        action: if input.use_tls {
            CaptureAction::Mitm
        } else {
            CaptureAction::Passthrough
        },
        stream_kind: StreamKind::WebSocket,
        frames: captured_frames,
        response_image_base64: None,
        note: Some(format!("WebSocket · {frame_count} frames")),
        ..CapturedExchange::default()
    });
    Ok(())
}

#[derive(Default)]
struct WsFrameDecoder {
    buf: Vec<u8>,
}

impl WsFrameDecoder {
    fn push(
        &mut self,
        bytes: &[u8],
        direction: FrameDirection,
        start: Instant,
        out: &Arc<Mutex<Vec<StreamFrame>>>,
    ) {
        if self.buf.len() + bytes.len() > 2 * 1024 * 1024 {
            self.buf.clear();
            return;
        }
        self.buf.extend_from_slice(bytes);
        loop {
            if self.buf.len() < 2 {
                break;
            }
            let b0 = self.buf[0];
            let b1 = self.buf[1];
            let opcode = b0 & 0x0f;
            let masked = (b1 & 0x80) != 0;
            let mut offset = 2usize;
            let payload_len: usize = match b1 & 0x7f {
                126 => {
                    if self.buf.len() < offset + 2 {
                        break;
                    }
                    let len = u16::from_be_bytes([self.buf[offset], self.buf[offset + 1]]) as usize;
                    offset += 2;
                    len
                }
                127 => {
                    if self.buf.len() < offset + 8 {
                        break;
                    }
                    let raw = u64::from_be_bytes([
                        self.buf[offset],
                        self.buf[offset + 1],
                        self.buf[offset + 2],
                        self.buf[offset + 3],
                        self.buf[offset + 4],
                        self.buf[offset + 5],
                        self.buf[offset + 6],
                        self.buf[offset + 7],
                    ]);
                    offset += 8;
                    usize::try_from(raw).unwrap_or(usize::MAX)
                }
                len => len as usize,
            };
            let mask_len = if masked { 4 } else { 0 };
            let Some(frame_end) = offset
                .checked_add(mask_len)
                .and_then(|v| v.checked_add(payload_len))
            else {
                self.buf.clear();
                break;
            };
            if self.buf.len() < frame_end {
                break;
            }
            let mask = if masked {
                Some([
                    self.buf[offset],
                    self.buf[offset + 1],
                    self.buf[offset + 2],
                    self.buf[offset + 3],
                ])
            } else {
                None
            };
            offset += mask_len;
            let mut payload = self.buf[offset..frame_end].to_vec();
            self.buf.drain(..frame_end);
            if let Some(key) = mask {
                for (i, byte) in payload.iter_mut().enumerate() {
                    *byte ^= key[i % 4];
                }
            }
            let op_label = match opcode {
                0 => "cont",
                1 => "text",
                2 => "binary",
                8 => "close",
                9 => "ping",
                10 => "pong",
                _ => "frame",
            };
            let text = match opcode {
                1 | 0 => truncate_str(&String::from_utf8_lossy(&payload)),
                8 => {
                    if payload.len() >= 2 {
                        let code = u16::from_be_bytes([payload[0], payload[1]]);
                        let reason = String::from_utf8_lossy(&payload[2..]);
                        format!("close({code}) {reason}").trim().to_owned()
                    } else {
                        "close".into()
                    }
                }
                _ => format!("<{} bytes {}>", payload.len(), op_label),
            };
            if let Ok(mut list) = out.lock()
                && list.len() < MAX_CAPTURED_FRAMES
            {
                let seq = (list.len() + 1) as u64;
                list.push(StreamFrame {
                    seq,
                    offset_ms: start.elapsed().as_millis() as u64,
                    direction,
                    event_type: None,
                    opcode: op_label.into(),
                    payload: text,
                    bytes: payload.len(),
                });
            }
        }
    }
}

async fn resolve_local_tcp_process(client_port: u16) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let query = format!("-iTCP:{client_port}");
        let fut = tokio::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", &query, "-sTCP:ESTABLISHED", "-F", "c"])
            .output();
        let output = tokio::time::timeout(Duration::from_millis(250), fut)
            .await
            .ok()?
            .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_lsof_client_process(&String::from_utf8_lossy(&output.stdout))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = client_port;
        None
    }
}

fn parse_lsof_client_process(output: &str) -> Option<String> {
    for line in output.lines() {
        let Some(raw) = line.strip_prefix('c') else {
            continue;
        };
        let name = raw.replace("\\x20", " ").trim().to_owned();
        if name.is_empty() {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        if lower == "vela" || lower == "vela-cli" || lower == "concord" || lower == "mihomo" {
            continue;
        }
        return Some(name);
    }
    None
}

async fn read_headers<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Vec<CaptureHeader>, VelaError> {
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|_| VelaError::Transport)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.trim_end_matches(['\r', '\n']).split_once(':') {
            headers.push(CaptureHeader {
                name: name.trim().to_owned(),
                value: value.trim().to_owned(),
            });
        }
        if headers.len() >= 128 {
            break;
        }
    }
    Ok(headers)
}

async fn read_body<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    headers: &[CaptureHeader],
) -> Result<Vec<u8>, VelaError> {
    let len = headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-length"))
        .and_then(|h| h.value.parse::<usize>().ok())
        .unwrap_or(0);
    if len == 0 {
        return Ok(Vec::new());
    }
    let bounded = len.min(4 * 1024 * 1024);
    let mut buf = vec![0u8; bounded];
    reader
        .read_exact(&mut buf)
        .await
        .map_err(|_| VelaError::Transport)?;
    Ok(buf)
}

async fn write_http_response<S: AsyncWrite + Unpin>(
    writer: &mut S,
    status: u16,
    headers: &[CaptureHeader],
    body: &[u8],
    bandwidth_kbps: u64,
    close_connection: bool,
) -> Result<(), VelaError> {
    let reason = match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "OK",
    };
    let mut head = format!("HTTP/1.1 {status} {reason}\r\n");
    for header in headers {
        let lower = header.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "transfer-encoding" | "content-length" | "connection"
        ) {
            continue;
        }
        head.push_str(&format!("{}: {}\r\n", header.name, header.value));
    }
    if close_connection {
        head.push_str("Connection: close\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    writer
        .write_all(head.as_bytes())
        .await
        .map_err(|_| VelaError::Transport)?;
    if bandwidth_kbps > 0 && !body.is_empty() {
        let bytes_per_sec = (bandwidth_kbps * 1000 / 8).max(1024);
        let chunk_size = 4096usize;
        for chunk in body.chunks(chunk_size) {
            writer
                .write_all(chunk)
                .await
                .map_err(|_| VelaError::Transport)?;
            let delay_ms = (chunk.len() as u64 * 1000) / bytes_per_sec;
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
        }
    } else if !body.is_empty() {
        writer
            .write_all(body)
            .await
            .map_err(|_| VelaError::Transport)?;
    }
    writer.flush().await.map_err(|_| VelaError::Transport)?;
    Ok(())
}

async fn serve_ca_portal(stream: &mut TcpStream, fingerprint: &str) -> Result<(), VelaError> {
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Vela Root CA Setup</title>
<style>body{{font-family:-apple-system,BlinkMacSystemFont,sans-serif;max-width:520px;margin:40px auto;padding:0 20px;color:#111;background:#fafafa}}
.card{{background:#fff;border:1px solid #e5e7eb;border-radius:14px;padding:24px}}
.btn{{display:inline-block;margin-top:16px;padding:12px 20px;border-radius:10px;background:#0a84ff;color:#fff;text-decoration:none;font-weight:600}}
code{{background:#f3f4f6;padding:2px 6px;border-radius:4px;font-size:13px}}</style>
</head><body><div class="card">
<h2>Vela Local Capture Root CA</h2>
<p>Install this certificate on your phone to inspect HTTPS requests for domains in your Vela MITM allowlist.</p>
<p>Fingerprint: <code>{fingerprint}</code></p>
<div style="display:flex;flex-wrap:wrap;gap:10px;margin-top:16px">
<a class="btn" style="margin-top:0" href="/ca/vela-root-ca.crt">Download CA (.crt · iOS/Android)</a>
<a class="btn" style="margin-top:0;background:#1f2937" href="/ca/vela-root-ca.cer">Download DER (.cer)</a>
</div>
<ol style="margin-top:20px;line-height:1.7">
<li><b>iOS</b>: Tap Download → Settings → Profile Downloaded → Install → General → About → Certificate Trust Settings → Enable full trust for <b>Vela Local Capture Root CA</b>.</li>
<li><b>Android</b>: Tap Download → Settings → Security → Encryption &amp; Credentials → Install a certificate → CA certificate.</li>
</ol></div></body></html>"#
    );
    let headers = vec![CaptureHeader {
        name: "Content-Type".into(),
        value: "text/html; charset=utf-8".into(),
    }];
    write_http_response(stream, 200, &headers, html.as_bytes(), 0, true).await
}

async fn serve_ca_cert(stream: &mut TcpStream, cert_pem: &str) -> Result<(), VelaError> {
    let headers = vec![
        CaptureHeader {
            name: "Content-Type".into(),
            value: "application/x-x509-ca-cert".into(),
        },
        CaptureHeader {
            name: "Content-Disposition".into(),
            value: "attachment; filename=\"vela-root-ca.crt\"".into(),
        },
    ];
    write_http_response(stream, 200, &headers, cert_pem.as_bytes(), 0, true).await
}

async fn serve_ca_cert_der(stream: &mut TcpStream, cert_pem: &str) -> Result<(), VelaError> {
    let der = CertificateDer::from_pem_slice(cert_pem.as_bytes())
        .map(|c| c.as_ref().to_vec())
        .unwrap_or_else(|_| cert_pem.as_bytes().to_vec());
    let headers = vec![
        CaptureHeader {
            name: "Content-Type".into(),
            value: "application/pkix-cert".into(),
        },
        CaptureHeader {
            name: "Content-Disposition".into(),
            value: "attachment; filename=\"vela-root-ca.cer\"".into(),
        },
    ];
    write_http_response(stream, 200, &headers, &der, 0, true).await
}

fn upsert_header(headers: &mut Vec<CaptureHeader>, name: &str, value: &str) {
    if let Some(existing) = headers
        .iter_mut()
        .find(|h| h.name.eq_ignore_ascii_case(name))
    {
        existing.value = value.to_owned();
    } else {
        headers.push(CaptureHeader {
            name: name.to_owned(),
            value: value.to_owned(),
        });
    }
}

fn should_drop(seed: i64, loss_pct: u8) -> bool {
    if loss_pct == 0 {
        return false;
    }
    ((seed.unsigned_abs() % 100) as u8) < loss_pct
}

fn decode_preview(bytes: &[u8], encoding: Option<&str>) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let decoded = if encoding.is_some_and(|e| e.to_ascii_lowercase().contains("gzip")) {
        let mut decoder = GzDecoder::new(bytes);
        let mut out = Vec::new();
        if decoder
            .by_ref()
            .take(MAX_CAPTURED_BODY_BYTES as u64)
            .read_to_end(&mut out)
            .is_ok()
        {
            out
        } else {
            bytes[..bytes.len().min(MAX_CAPTURED_BODY_BYTES)].to_vec()
        }
    } else {
        bytes[..bytes.len().min(MAX_CAPTURED_BODY_BYTES)].to_vec()
    };
    let text = String::from_utf8_lossy(&decoded);
    truncate_str(&text)
}

fn truncate_str(s: &str) -> String {
    if s.len() <= MAX_CAPTURED_BODY_BYTES {
        return s.to_owned();
    }
    let mut end = MAX_CAPTURED_BODY_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… (truncated)", &s[..end])
}

fn split_host_port(target: &str, default_port: u16) -> (String, u16) {
    if let Some((host, port)) = target.rsplit_once(':')
        && let Ok(p) = port.parse::<u16>()
    {
        return (host.trim_matches(['[', ']']).to_owned(), p);
    }
    (target.trim_matches(['[', ']']).to_owned(), default_port)
}

fn split_url_host_path(url: &str, host_header: &str, fallback_path: &str) -> (String, String) {
    if let Ok(parsed) = reqwest::Url::parse(url) {
        let host = parsed.host_str().unwrap_or(host_header).to_owned();
        let mut path = parsed.path().to_owned();
        if let Some(q) = parsed.query() {
            path.push('?');
            path.push_str(q);
        }
        return (host, path);
    }
    (host_header.to_owned(), fallback_path.to_owned())
}

pub(super) async fn replay_exchange(
    state: Arc<SharedState>,
    exchange: CapturedExchange,
) -> Result<CapturedExchange, VelaError> {
    if exchange.method.eq_ignore_ascii_case("CONNECT") {
        return Err(VelaError::Configuration(
            "Cannot replay a raw CONNECT tunnel; add the host to the MITM allowlist first.".into(),
        ));
    }
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();
    let config = state.config.read().map(|c| c.clone()).unwrap_or_default();

    // Check active Map Local mock rule first
    if let Some(mock) = config
        .mock_rules
        .iter()
        .find(|r| r.enabled && glob_match(&r.url_pattern, &exchange.url))
    {
        let body_bytes = mock.body.as_bytes().to_vec();
        let resp_headers = vec![
            CaptureHeader {
                name: "Content-Type".into(),
                value: mock.content_type.clone(),
            },
            CaptureHeader {
                name: "X-Vela-Mock".into(),
                value: mock.url_pattern.clone(),
            },
        ];
        let recorded = state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: "127.0.0.1".into(),
            client_process: Some("Vela Replay".into()),
            method: exchange.method,
            scheme: exchange.scheme,
            host: exchange.host,
            path: exchange.path,
            url: exchange.url,
            status: Some(mock.status_code),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: exchange.request_headers,
            response_headers: resp_headers,
            request_body: exchange.request_body,
            response_body: mock.body.clone(),
            request_bytes: exchange.request_bytes,
            response_bytes: body_bytes.len(),
            action: CaptureAction::Mocked,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            note: Some(format!("Replayed · Map Local: {}", mock.url_pattern)),
            ..CapturedExchange::default()
        });
        return Ok(recorded);
    }

    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let mut builder = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30));
    if upstream_port != 0
        && let Ok(proxy) = reqwest::Proxy::all(format!("http://127.0.0.1:{upstream_port}"))
    {
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|_| VelaError::Transport)?;
    let req_method =
        reqwest::Method::from_bytes(exchange.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req_builder = client.request(req_method, &exchange.url);
    for h in &exchange.request_headers {
        let lower = h.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "proxy-connection" | "connection" | "accept-encoding"
        ) {
            continue;
        }
        req_builder = req_builder.header(&h.name, &h.value);
    }
    if !exchange.request_body.is_empty() {
        req_builder = req_builder.body(exchange.request_body.clone());
    }
    let resp = req_builder.send().await.map_err(|_| VelaError::Transport)?;
    let status_code = resp.status().as_u16();
    let resp_headers: Vec<CaptureHeader> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            v.to_str().ok().map(|val| CaptureHeader {
                name: k.as_str().to_owned(),
                value: val.to_owned(),
            })
        })
        .collect();
    let resp_bytes = resp.bytes().await.map_err(|_| VelaError::Transport)?;
    let content_encoding = resp_headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
        .map(|h| h.value.as_str());
    let response_body = decode_preview(&resp_bytes, content_encoding);
    let is_sse = resp_headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("content-type")
            && h.value.to_ascii_lowercase().contains("text/event-stream")
    });
    let frames = if is_sse {
        parse_sse_frames(&response_body)
    } else {
        Vec::new()
    };
    let is_https = exchange.scheme == "https";
    let recorded = state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: "127.0.0.1".into(),
        client_process: Some("Vela Replay".into()),
        method: exchange.method,
        scheme: exchange.scheme,
        host: exchange.host,
        path: exchange.path,
        url: exchange.url,
        status: Some(status_code),
        elapsed_ms: start.elapsed().as_millis() as u64,
        request_headers: exchange.request_headers,
        response_headers: resp_headers,
        request_body: exchange.request_body,
        response_body,
        request_bytes: exchange.request_bytes,
        response_bytes: resp_bytes.len(),
        action: if is_https {
            CaptureAction::Mitm
        } else {
            CaptureAction::Passthrough
        },
        stream_kind: if is_sse {
            StreamKind::Sse
        } else {
            StreamKind::None
        },
        frames,
        response_image_base64: None,
        note: Some("Replayed from Vela".into()),
        ..CapturedExchange::default()
    });
    Ok(recorded)
}

pub(super) async fn compose_exchange(
    state: Arc<SharedState>,
    req: ComposeRequest,
) -> Result<CapturedExchange, VelaError> {
    let url = req.url.trim().to_owned();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(VelaError::Configuration(
            "URL must start with http:// or https://".into(),
        ));
    }
    let method = req.method.trim().to_ascii_uppercase();
    let method = if method.is_empty() {
        "GET".into()
    } else {
        method
    };
    let scheme = if url.starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let (host, path) = split_url_host_path(&url, "", "/");
    let draft = CapturedExchange {
        id: 0,
        started_at_ms: 0,
        local_time: String::new(),
        client_ip: "127.0.0.1".into(),
        client_process: Some("Vela Composer".into()),
        method,
        scheme: scheme.into(),
        host,
        path,
        url,
        status: None,
        elapsed_ms: 0,
        request_headers: req.headers,
        response_headers: Vec::new(),
        request_bytes: req.body.len(),
        request_body: req.body,
        response_body: String::new(),
        response_bytes: 0,
        action: if scheme == "https" {
            CaptureAction::Mitm
        } else {
            CaptureAction::Passthrough
        },
        stream_kind: StreamKind::None,
        frames: Vec::new(),
        response_image_base64: None,
        note: Some("Composed from Vela".into()),
        ..CapturedExchange::default()
    };
    let mut recorded = replay_exchange(state.clone(), draft).await?;
    recorded.client_process = Some("Vela Composer".into());
    recorded.note = Some(match recorded.note {
        Some(n) if n.contains("Map Local") => n.replace("Replayed", "Composed"),
        _ => "Composed from Vela".into(),
    });
    if let Ok(mut guard) = state.exchanges.lock()
        && let Some(item) = guard.iter_mut().find(|e| e.id == recorded.id)
    {
        item.client_process = recorded.client_process.clone();
        item.note = recorded.note.clone();
    }
    state.publish();
    Ok(recorded)
}

/// Invokes a native HTTP/2 unary gRPC call (supports both `https://` TLS+ALPN `h2` and `http://` h2c),
/// encodes/decodes Protobuf payloads using compiled `.proto` schemas, preserves HTTP/2 response trailers
/// (`grpc-status`, `grpc-message`), and records the exchange in Capture.
pub(super) async fn invoke_grpc_client(
    state: Arc<SharedState>,
    req: GrpcClientRequest,
) -> Result<CapturedExchange, VelaError> {
    let endpoint = req.endpoint.trim().trim_end_matches('/').to_owned();
    if !(endpoint.starts_with("http://") || endpoint.starts_with("https://")) {
        return Err(VelaError::Configuration(
            "gRPC endpoint must start with http:// or https://".into(),
        ));
    }
    let raw_service = req.service.trim().trim_start_matches('/');
    let raw_method = req.method.trim().trim_start_matches('/');
    let (service, method) = if raw_method.is_empty()
        && let Some((svc, m)) = raw_service.split_once('/')
    {
        (svc.trim().to_owned(), m.trim().to_owned())
    } else {
        (raw_service.to_owned(), raw_method.to_owned())
    };
    if service.is_empty() || method.is_empty() {
        return Err(VelaError::Configuration(
            "gRPC service and method must be non-empty".into(),
        ));
    }

    let req_frame = state
        .plugins
        .encode_grpc_request(&service, &method, &req.body_json)?;
    let full_path = format!("/{service}/{method}");
    let full_url = format!("{endpoint}{full_path}");
    let parsed = reqwest::Url::parse(&full_url)
        .map_err(|e| VelaError::Configuration(format!("Invalid gRPC URL `{full_url}`: {e}")))?;
    let scheme = parsed.scheme().to_owned();
    let target_host = parsed
        .host_str()
        .ok_or_else(|| VelaError::Configuration("gRPC endpoint is missing a host".into()))?
        .to_owned();
    let target_port = parsed
        .port_or_known_default()
        .ok_or_else(|| VelaError::Configuration("Unsupported gRPC endpoint scheme".into()))?;
    let default_port = if scheme == "https" { 443 } else { 80 };
    let authority = if target_port == default_port {
        target_host.clone()
    } else {
        format!("{target_host}:{target_port}")
    };

    let mut req_headers = vec![
        CaptureHeader {
            name: "host".into(),
            value: authority,
        },
        CaptureHeader {
            name: "content-type".into(),
            value: "application/grpc".into(),
        },
        CaptureHeader {
            name: "te".into(),
            value: "trailers".into(),
        },
    ];
    for h in &req.headers {
        let lower = h.name.trim().to_ascii_lowercase();
        if lower.is_empty()
            || matches!(
                lower.as_str(),
                "host"
                    | "content-type"
                    | "te"
                    | "connection"
                    | "keep-alive"
                    | "proxy-connection"
                    | "transfer-encoding"
                    | "upgrade"
                    | "content-length"
            )
        {
            continue;
        }
        req_headers.push(CaptureHeader {
            name: lower,
            value: h.value.clone(),
        });
    }

    let timeout = Duration::from_millis(req.timeout_ms.unwrap_or(15_000).clamp(100, 120_000));
    let start = Instant::now();
    let (started_at_ms, local_time) = now_ms_and_hms();

    let upstream = tokio::time::timeout(
        timeout,
        send_grpc_h2_request(
            &state,
            &parsed,
            &target_host,
            target_port,
            &req_headers,
            &req_frame,
        ),
    )
    .await
    .map_err(|_| {
        VelaError::Unavailable(format!(
            "gRPC call timed out after {}ms",
            timeout.as_millis()
        ))
    })?
    .map_err(VelaError::Unavailable)?;

    let elapsed_ms = start.elapsed().as_millis() as u64;
    let method_meta = state
        .plugins
        .list_grpc_methods()
        .into_iter()
        .find(|m| m.service == service && m.method == method);
    let decoded_response_body = state
        .plugins
        .decode_grpc_response(&service, &method, &upstream.body)
        .ok();
    let pretty_req_json = {
        let trimmed = req.body_json.trim();
        let src = if trimmed.is_empty() { "{}" } else { trimmed };
        serde_json::from_str::<serde_json::Value>(src)
            .ok()
            .and_then(|v| serde_json::to_string_pretty(&v).ok())
            .unwrap_or_else(|| src.to_owned())
    };
    let grpc_status = upstream
        .trailers
        .iter()
        .chain(upstream.headers.iter())
        .find(|h| h.name.eq_ignore_ascii_case("grpc-status"))
        .map(|h| h.value.as_str());
    let grpc_message = upstream
        .trailers
        .iter()
        .chain(upstream.headers.iter())
        .find(|h| h.name.eq_ignore_ascii_case("grpc-message"))
        .map(|h| h.value.as_str());
    let note = match (grpc_status, grpc_message) {
        (Some(code), Some(msg)) if !msg.is_empty() => Some(format!("gRPC status {code} ({msg})")),
        (Some(code), _) => Some(format!("gRPC status {code}")),
        _ => Some("Sent from Vela gRPC Client".into()),
    };

    let recorded = state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: "127.0.0.1".into(),
        client_process: Some("Vela gRPC Client".into()),
        method: "POST".into(),
        scheme: scheme.clone(),
        host: target_host,
        path: full_path,
        url: full_url,
        status: Some(upstream.status),
        elapsed_ms,
        request_headers: req_headers,
        response_headers: upstream.headers,
        response_trailers: upstream.trailers,
        http_version: Some("HTTP/2".into()),
        request_body: format!("<gRPC binary · {} bytes>", req_frame.len()),
        response_body: format!("<gRPC binary · {} bytes>", upstream.body.len()),
        request_bytes: req_frame.len(),
        response_bytes: upstream.body.len(),
        action: if scheme == "https" {
            CaptureAction::Mitm
        } else {
            CaptureAction::Passthrough
        },
        protocol_tag: Some("gRPC".into()),
        decoded_request_body: Some(pretty_req_json),
        decoded_request_type: method_meta.as_ref().map(|m| m.input_type.clone()),
        decoded_response_body,
        decoded_response_type: method_meta.map(|m| m.output_type),
        note,
        ..CapturedExchange::default()
    });
    Ok(recorded)
}

async fn send_grpc_h2_request(
    state: &Arc<SharedState>,
    parsed: &reqwest::Url,
    target_host: &str,
    target_port: u16,
    headers: &[CaptureHeader],
    req_frame: &[u8],
) -> Result<UpstreamHttpResponse, String> {
    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let tcp = if upstream_port != 0 {
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, upstream_port))
            .await
            .map_err(|e| format!("upstream proxy connect error: {e}"))?;
        let connect_req = format!(
            "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n\r\n"
        );
        s.write_all(connect_req.as_bytes())
            .await
            .map_err(|e| format!("upstream CONNECT write failed: {e}"))?;
        let mut buf = [0u8; 1024];
        let n = s
            .read(&mut buf)
            .await
            .map_err(|e| format!("upstream CONNECT read failed: {e}"))?;
        if !String::from_utf8_lossy(&buf[..n]).contains("200") {
            return Err("upstream proxy rejected CONNECT tunnel".into());
        }
        s
    } else {
        let connect_host = target_host.trim_matches(['[', ']']);
        TcpStream::connect((connect_host, target_port))
            .await
            .map_err(|e| format!("gRPC TCP connect failed: {e}"))?
    };

    let uri = Uri::try_from(parsed.as_str())
        .map_err(|e| format!("invalid HTTP/2 URI `{}`: {e}", parsed.as_str()))?;
    let mut req_builder = Request::builder().method(Method::POST).uri(uri);
    for h in headers {
        let lower = h.name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host"
                | "connection"
                | "keep-alive"
                | "proxy-connection"
                | "transfer-encoding"
                | "upgrade"
                | "content-length"
        ) {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(h.name.as_bytes()),
            HeaderValue::from_str(&h.value),
        ) {
            req_builder = req_builder.header(name, val);
        }
    }
    let h2_req = req_builder
        .body(Full::new(Bytes::copy_from_slice(req_frame)))
        .map_err(|e| format!("failed to build gRPC HTTP/2 request: {e}"))?;

    if parsed.scheme() == "https" {
        let client_cfg = state
            .ca
            .upstream_client_config()
            .map_err(|e| format!("gRPC TLS config error: {e}"))?;
        let server_name = ServerName::try_from(target_host.trim_matches(['[', ']']).to_owned())
            .map_err(|_| format!("invalid TLS server name `{target_host}`"))?;
        let tls = TlsConnector::from(client_cfg)
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("gRPC TLS handshake failed: {e}"))?;
        let (mut sender, conn) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
            .handshake(TokioIo::new(tls))
            .await
            .map_err(|e| format!("gRPC HTTP/2 handshake failed: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let resp = sender
            .send_request(h2_req)
            .await
            .map_err(|e| format!("gRPC HTTP/2 request failed: {e}"))?;
        collect_hyper_response(resp).await
    } else {
        // Plaintext HTTP/2 prior knowledge (h2c) for local/internal gRPC endpoints.
        let (mut sender, conn) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
            .handshake(TokioIo::new(tcp))
            .await
            .map_err(|e| format!("gRPC h2c handshake failed: {e}"))?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let resp = sender
            .send_request(h2_req)
            .await
            .map_err(|e| format!("gRPC h2c request failed: {e}"))?;
        collect_hyper_response(resp).await
    }
}

pub async fn list_booted_simulators() -> Vec<SimulatorDevice> {
    #[cfg(target_os = "macos")]
    {
        let output = tokio::process::Command::new("/usr/bin/xcrun")
            .args(["simctl", "list", "devices", "booted", "-j"])
            .output()
            .await;
        match output {
            Ok(out) if out.status.success() => {
                parse_simctl_booted_devices(&String::from_utf8_lossy(&out.stdout))
            }
            _ => Vec::new(),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

fn parse_simctl_booted_devices(raw_json: &str) -> Vec<SimulatorDevice> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return Vec::new();
    };
    let Some(devices) = val.get("devices").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (runtime_key, list) in devices {
        let runtime = runtime_key
            .rsplit('.')
            .next()
            .unwrap_or(runtime_key)
            .replace('-', " ");
        let Some(arr) = list.as_array() else {
            continue;
        };
        for item in arr {
            let state = item["state"].as_str().unwrap_or("");
            if !state.eq_ignore_ascii_case("booted") {
                continue;
            }
            let udid = item["udid"].as_str().unwrap_or("").to_owned();
            let name = item["name"].as_str().unwrap_or("iOS Simulator").to_owned();
            if !udid.is_empty() {
                out.push(SimulatorDevice {
                    udid,
                    name,
                    runtime: runtime.clone(),
                    state: state.to_owned(),
                });
            }
        }
    }
    out
}

pub(super) async fn install_simulator_root_ca(
    cert_path: PathBuf,
    udid: Option<String>,
) -> Result<String, VelaError> {
    #[cfg(target_os = "macos")]
    {
        if !cert_path.exists() {
            return Err(VelaError::Unavailable(
                "Root CA certificate not generated yet. Enable Capture Proxy first.".into(),
            ));
        }
        let target_udids: Vec<(String, String)> = if let Some(id) = udid {
            vec![(id, "selected simulator".into())]
        } else {
            let booted = list_booted_simulators().await;
            if booted.is_empty() {
                return Err(VelaError::Unavailable(
                    "No booted iOS Simulator found. Boot a simulator in Xcode first.".into(),
                ));
            }
            booted.into_iter().map(|d| (d.udid, d.name)).collect()
        };
        let mut installed_names = Vec::new();
        for (id, name) in target_udids {
            let output = tokio::process::Command::new("/usr/bin/xcrun")
                .arg("simctl")
                .arg("keychain")
                .arg(&id)
                .arg("add-root-cert")
                .arg(&cert_path)
                .output()
                .await
                .map_err(|e| VelaError::Io(e.kind().to_string()))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Err(VelaError::Unavailable(if stderr.is_empty() {
                    format!("simctl failed for {name}")
                } else {
                    stderr
                }));
            }
            installed_names.push(name);
        }
        Ok(format!(
            "Vela Root CA installed into iOS Simulator: {}.",
            installed_names.join(", ")
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (cert_path, udid);
        Err(VelaError::Unavailable(
            "iOS Simulator CA installation is only supported on macOS.".into(),
        ))
    }
}

pub async fn is_mac_root_ca_trusted(cert_path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        if !cert_path.exists() {
            return false;
        }
        tokio::process::Command::new("/usr/bin/security")
            .args(["verify-cert", "-c"])
            .arg(cert_path)
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cert_path;
        false
    }
}

pub(super) async fn install_mac_root_ca(cert_path: PathBuf) -> Result<String, VelaError> {
    #[cfg(target_os = "macos")]
    {
        if !cert_path.exists() {
            return Err(VelaError::Unavailable(
                "Root CA certificate not generated yet. Enable Capture Proxy first.".into(),
            ));
        }
        let home = std::env::var_os("HOME")
            .ok_or_else(|| VelaError::Unavailable("HOME directory unavailable".into()))?;
        let keychain = PathBuf::from(home)
            .join("Library")
            .join("Keychains")
            .join("login.keychain-db");
        let output = tokio::process::Command::new("/usr/bin/security")
            .arg("add-trusted-cert")
            .arg("-r")
            .arg("trustRoot")
            .arg("-k")
            .arg(&keychain)
            .arg(&cert_path)
            .output()
            .await
            .map_err(|e| VelaError::Io(e.kind().to_string()))?;
        if output.status.success() {
            Ok("Vela Root CA installed & trusted in login Keychain.".into())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Err(VelaError::Unavailable(if stderr.is_empty() {
                "Keychain authorization was cancelled.".into()
            } else {
                stderr
            }))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cert_path;
        Err(VelaError::Unavailable(
            "One-click Root CA installation is currently supported on macOS.".into(),
        ))
    }
}

fn is_binary_decoded(decoded: &vela_plugin::DecodedPayload, raw: &[u8]) -> bool {
    decoded.grpc_framed
        || matches!(decoded.protocol.as_str(), "gRPC" | "Protobuf")
        || std::str::from_utf8(raw).is_err()
}

fn extract_decode_attribution(
    req: Option<&vela_plugin::DecodedPayload>,
    res: Option<&vela_plugin::DecodedPayload>,
) -> (Option<String>, Option<String>) {
    let pick = if res
        .and_then(|d| d.plugin_id.as_deref())
        .is_some_and(|id| id.starts_with("ext."))
    {
        res
    } else if req
        .and_then(|d| d.plugin_id.as_deref())
        .is_some_and(|id| id.starts_with("ext."))
    {
        req
    } else {
        res.or(req)
    };
    (
        pick.and_then(|d| d.plugin_name.clone()),
        pick.and_then(|d| d.plugin_id.clone()),
    )
}

pub(super) fn demo_snapshot(
    config: Option<CaptureConfig>,
    rule_packs: Vec<RulePackSummary>,
) -> CaptureSnapshot {
    let mut cfg = config.unwrap_or_default();
    cfg.enabled = true;
    if cfg.mock_rules.is_empty() {
        cfg.mock_rules.push(vela_domain::MockRule {
            id: "demo-mock-1".into(),
            enabled: true,
            group: "Staging".into(),
            url_pattern: "*/v1/feature-flags*".into(),
            status_code: 200,
            content_type: "application/json".into(),
            body: r#"{"beta_capture":true,"mobile_inspector":"enabled","source":"vela-map-local"}"#
                .into(),
        });
    }
    if cfg.rewrite_rules.is_empty() {
        cfg.rewrite_rules.push(vela_domain::RewriteRule {
            id: "demo-rw-1".into(),
            enabled: true,
            group: "Staging".into(),
            url_pattern: "*api.github.com*".into(),
            kind: RewriteKind::SetResponseHeader {
                name: "X-Vela-Debug".into(),
                value: "inspected".into(),
            },
        });
    }
    if cfg.breakpoints.is_empty() {
        cfg.breakpoints.push(BreakpointRule {
            id: "demo-bp-1".into(),
            enabled: false,
            url_pattern: "*/v1/checkout*".into(),
            method: Some("POST".into()),
            break_request: true,
            break_response: false,
        });
    }
    let ca_url = "http://vela.ca".to_owned();
    let demo_jwt = vela_domain::encode_jwt(
        r#"{"alg":"HS256","typ":"JWT"}"#,
        r#"{"sub":"u_9842","name":"Nick","role":"admin","iss":"vela.auth","iat":1765000000,"exp":1999999999}"#,
        "vela-demo-secret",
        vela_domain::JwtAlgorithm::Hs256,
    )
    .unwrap_or_default();
    let exchanges = vec![
        CapturedExchange {
            id: 10,
            started_at_ms: 1_765_000_144_000,
            local_time: "10:42:42".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("Google Chrome".into()),
            method: "GET".into(),
            scheme: "https".into(),
            host: "events.example.test".into(),
            path: "/v1/orders/stream?channel=fulfillment".into(),
            url: "https://events.example.test/v1/orders/stream?channel=fulfillment".into(),
            status: Some(200),
            elapsed_ms: 615,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "events.example.test".into(),
                },
                CaptureHeader {
                    name: "Accept".into(),
                    value: "text/event-stream".into(),
                },
                CaptureHeader {
                    name: "Authorization".into(),
                    value: format!("Bearer {demo_jwt}"),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "text/event-stream; charset=utf-8".into(),
                },
                CaptureHeader {
                    name: "cache-control".into(),
                    value: "no-cache".into(),
                },
            ],
            request_body: String::new(),
            response_body: "id: evt_101\nevent: order.updated\nretry: 3000\ndata: {\"order_id\":\"ord_101\",\"status\":\"shipped\",\"carrier\":\"SF\"}\n\nid: evt_102\nevent: order.delivered\ndata: {\"order_id\":\"ord_101\",\"status\":\"delivered\",\"signed_by\":\"Nick\"}\n\n".into(),
            request_bytes: 0,
            response_bytes: 214,
            action: CaptureAction::Mitm,
            stream_kind: StreamKind::Sse,
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 120,
                    direction: FrameDirection::Event,
                    event_type: Some("order.updated".into()),
                    opcode: "sse".into(),
                    payload: r#"{"order_id":"ord_101","status":"shipped","carrier":"SF"}"#.into(),
                    bytes: 58,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 540,
                    direction: FrameDirection::Event,
                    event_type: Some("order.delivered".into()),
                    opcode: "sse".into(),
                    payload: r#"{"order_id":"ord_101","status":"delivered","signed_by":"Nick"}"#.into(),
                    bytes: 62,
                },
            ],
            note: Some("SSE stream · 2 events".into()),
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 9,
            started_at_ms: 1_765_000_142_000,
            local_time: "10:42:40".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("VelaRPC Client".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "rpc.example.test".into(),
            path: "/user.v1.UserService/GetProfile".into(),
            url: "https://rpc.example.test/user.v1.UserService/GetProfile".into(),
            status: Some(200),
            elapsed_ms: 42,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "rpc.example.test".into(),
                },
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/grpc".into(),
                },
                CaptureHeader {
                    name: "X-Canary".into(),
                    value: "1".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/grpc".into(),
                },
                CaptureHeader {
                    name: "Grpc-Status".into(),
                    value: "0".into(),
                },
            ],
            response_trailers: vec![
                CaptureHeader {
                    name: "grpc-status".into(),
                    value: "0".into(),
                },
            ],
            http_version: Some("HTTP/2".into()),
            request_body: "<gRPC binary · 18 bytes>".into(),
            response_body: "<gRPC binary · 46 bytes>".into(),
            request_bytes: 18,
            response_bytes: 46,
            action: CaptureAction::Rewritten,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            matched_rules: vec![
                RuleHitRecord {
                    pack: "checkout-debug".into(),
                    rule_id: "canary-header".into(),
                    stage: RuleHitStage::Request,
                    summary: "+header:X-Canary".into(),
                },
                RuleHitRecord {
                    pack: "checkout-debug".into(),
                    rule_id: "patch-vip-proto".into(),
                    stage: RuleHitStage::Response,
                    summary: "json_patch (Protobuf)".into(),
                },
            ],
            original_response_body: Some(
                "{\n  \"userId\": \"u_9842\",\n  \"name\": \"Nick\",\n  \"isVip\": false,\n  \"quota\": 100\n}"
                    .into(),
            ),
            protocol_tag: Some("gRPC".into()),
            decoded_request_body: Some(
                "{\n  \"userId\": \"u_9842\",\n  \"includeRoles\": true\n}".into(),
            ),
            decoded_request_type: Some("user.v1.GetProfileRequest".into()),
            decoded_response_body: Some(
                "{\n  \"userId\": \"u_9842\",\n  \"name\": \"Nick\",\n  \"isVip\": true,\n  \"quota\": 9999\n}"
                    .into(),
            ),
            decoded_response_type: Some("user.v1.GetProfileResponse".into()),
            note: Some("Rule checkout-debug/patch-vip-proto: json_patch (Protobuf)".into()),
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 7,
            started_at_ms: 1_765_000_136_000,
            local_time: "10:42:34".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("Google Chrome".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.example.test".into(),
            path: "/graphql".into(),
            url: "https://api.example.test/graphql".into(),
            status: Some(200),
            elapsed_ms: 68,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "api.example.test".into(),
                },
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/json".into(),
                },
                CaptureHeader {
                    name: "Cookie".into(),
                    value: "vela_sid=demo_991a7f; theme=light".into(),
                },
                CaptureHeader {
                    name: "Authorization".into(),
                    value: format!("Bearer {demo_jwt}"),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "application/json; charset=utf-8".into(),
                },
                CaptureHeader {
                    name: "set-cookie".into(),
                    value: "csrf_token=tok_88a1bc; Path=/; HttpOnly; SameSite=Lax".into(),
                },
            ],
            request_body: r#"{"operationName":"GetOrderList","variables":{"limit":5,"status":"PAID"},"query":"query GetOrderList($limit: Int!) { orders(limit: $limit) { id total status } }"}"#.into(),
            response_body: r#"{"data":{"orders":[{"id":"ord_101","total":49.0,"status":"PAID"},{"id":"ord_102","total":19.5,"status":"PAID"}]}}"#.into(),
            request_bytes: 164,
            response_bytes: 121,
            action: CaptureAction::Mitm,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            note: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 6,
            started_at_ms: 1_765_000_132_000,
            local_time: "10:42:30".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("Cursor".into()),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.openai.com".into(),
            path: "/v1/chat/completions".into(),
            url: "https://api.openai.com/v1/chat/completions".into(),
            status: Some(200),
            elapsed_ms: 842,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "api.openai.com".into(),
                },
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/json".into(),
                },
                CaptureHeader {
                    name: "Accept".into(),
                    value: "text/event-stream".into(),
                },
                CaptureHeader {
                    name: "User-Agent".into(),
                    value: "Cursor/0.48 (macOS arm64)".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "text/event-stream; charset=utf-8".into(),
                },
                CaptureHeader {
                    name: "x-request-id".into(),
                    value: "req_sse_91a8c2".into(),
                },
            ],
            request_body: r#"{"model":"gpt-4.1","stream":true,"messages":[{"role":"user","content":"Summarize Vela v0.9.0"}]}"#.into(),
            response_body: "event: message\ndata: {\"id\":\"chatcmpl-1\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Vela \"}}]}\n\nevent: message\ndata: {\"id\":\"chatcmpl-1\",\"choices\":[{\"delta\":{\"content\":\"captures SSE & WebSocket streams natively.\"}}]}\n\nevent: message\ndata: [DONE]\n\n".into(),
            request_bytes: 101,
            response_bytes: 278,
            action: CaptureAction::Mitm,
            stream_kind: StreamKind::Sse,
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 142,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"id":"chatcmpl-1","choices":[{"delta":{"role":"assistant","content":"Vela "}}]}"#.into(),
                    bytes: 82,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 368,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"id":"chatcmpl-1","choices":[{"delta":{"content":"captures SSE & WebSocket streams natively."}}]}"#.into(),
                    bytes: 101,
                },
                StreamFrame {
                    seq: 3,
                    offset_ms: 840,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: "[DONE]".into(),
                    bytes: 6,
                },
            ],
            note: Some("SSE stream · 3 events".into()),
            response_image_base64: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 5,
            started_at_ms: 1_765_000_126_000,
            local_time: "10:42:24".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("Google Chrome".into()),
            method: "GET".into(),
            scheme: "wss".into(),
            host: "stream.example.test".into(),
            path: "/v1/realtime?channel=orders".into(),
            url: "wss://stream.example.test/v1/realtime?channel=orders".into(),
            status: Some(101),
            elapsed_ms: 1240,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "stream.example.test".into(),
                },
                CaptureHeader {
                    name: "Upgrade".into(),
                    value: "websocket".into(),
                },
                CaptureHeader {
                    name: "Connection".into(),
                    value: "Upgrade".into(),
                },
                CaptureHeader {
                    name: "Sec-WebSocket-Version".into(),
                    value: "13".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "Upgrade".into(),
                    value: "websocket".into(),
                },
                CaptureHeader {
                    name: "Connection".into(),
                    value: "Upgrade".into(),
                },
            ],
            request_body: String::new(),
            response_body: "↑ [text] {\"op\":\"subscribe\",\"channel\":\"orders\"}\n↓ [text] {\"op\":\"subscribed\",\"seq\":1}\n↓ [text] {\"op\":\"tick\",\"order_id\":\"ord_42\",\"status\":\"paid\"}".into(),
            request_bytes: 54,
            response_bytes: 162,
            action: CaptureAction::Mitm,
            stream_kind: StreamKind::WebSocket,
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 18,
                    direction: FrameDirection::Outbound,
                    event_type: None,
                    opcode: "text".into(),
                    payload: r#"{"op":"subscribe","channel":"orders"}"#.into(),
                    bytes: 37,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 46,
                    direction: FrameDirection::Inbound,
                    event_type: None,
                    opcode: "text".into(),
                    payload: r#"{"op":"subscribed","seq":1}"#.into(),
                    bytes: 27,
                },
                StreamFrame {
                    seq: 3,
                    offset_ms: 612,
                    direction: FrameDirection::Inbound,
                    event_type: None,
                    opcode: "text".into(),
                    payload: r#"{"op":"tick","order_id":"ord_42","status":"paid","amount":29.9}"#.into(),
                    bytes: 63,
                },
            ],
            note: Some("WebSocket · 3 frames".into()),
            response_image_base64: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 4,
            started_at_ms: 1_765_000_120_000,
            local_time: "10:42:18".into(),
            client_ip: "192.168.1.42".into(),
            client_process: Some("iOS Simulator".into()),
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.example.test".into(),
            path: "/v1/feature-flags?platform=ios&env=staging&version=2.4.1".into(),
            url: "https://api.example.test/v1/feature-flags?platform=ios&env=staging&version=2.4.1".into(),
            status: Some(200),
            elapsed_ms: 2,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "api.example.test".into(),
                },
                CaptureHeader {
                    name: "User-Agent".into(),
                    value: "VelaMobileDemo/2.4.1 (iPhone16,2; iOS 18.2)".into(),
                },
                CaptureHeader {
                    name: "Accept".into(),
                    value: "application/json".into(),
                },
                CaptureHeader {
                    name: "Accept-Encoding".into(),
                    value: "gzip, deflate, br".into(),
                },
                CaptureHeader {
                    name: "X-Device-Id".into(),
                    value: "iphone-9f3c2a18".into(),
                },
                CaptureHeader {
                    name: "X-Request-Id".into(),
                    value: "req_01jfk92m8x4a".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/json; charset=utf-8".into(),
                },
                CaptureHeader {
                    name: "Cache-Control".into(),
                    value: "no-store, max-age=0".into(),
                },
                CaptureHeader {
                    name: "X-Vela-Mock".into(),
                    value: "*/v1/feature-flags*".into(),
                },
                CaptureHeader {
                    name: "Content-Length".into(),
                    value: "118".into(),
                },
            ],
            request_body: String::new(),
            response_body: r#"{"beta_capture":true,"mobile_inspector":"enabled","rollout_pct":100,"features":{"sse":true,"ws":true,"diff":true},"source":"vela-map-local"}"#.into(),
            request_bytes: 0,
            response_bytes: 152,
            action: CaptureAction::Mocked,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            note: Some("Map Local: */v1/feature-flags*".into()),
            response_image_base64: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 3,
            started_at_ms: 1_765_000_114_000,
            local_time: "10:42:12".into(),
            client_ip: "192.168.1.42".into(),
            client_process: None,
            method: "POST".into(),
            scheme: "https".into(),
            host: "httpbin.org".into(),
            path: "/anything/checkout?currency=USD".into(),
            url: "https://httpbin.org/anything/checkout?currency=USD".into(),
            status: Some(200),
            elapsed_ms: 146,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "httpbin.org".into(),
                },
                CaptureHeader {
                    name: "Content-Type".into(),
                    value: "application/json".into(),
                },
                CaptureHeader {
                    name: "Authorization".into(),
                    value: "Bearer demo-token-8a4f".into(),
                },
                CaptureHeader {
                    name: "User-Agent".into(),
                    value: "VelaMobileDemo/2.4.1 (iPhone; iOS 18.2)".into(),
                },
                CaptureHeader {
                    name: "X-Trace-Id".into(),
                    value: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "application/json".into(),
                },
                CaptureHeader {
                    name: "server".into(),
                    value: "gunicorn/19.9.0".into(),
                },
                CaptureHeader {
                    name: "access-control-allow-origin".into(),
                    value: "*".into(),
                },
                CaptureHeader {
                    name: "x-envoy-upstream-service-time".into(),
                    value: "38".into(),
                },
            ],
            request_body: r#"{"device":"iPhone 16 Pro","event":"checkout_tap","items":[{"sku":"vela-pro","qty":1}]}"#.into(),
            response_body: r#"{"method":"POST","origin":"198.51.100.42","json":{"device":"iPhone 16 Pro","event":"checkout_tap","items":[{"sku":"vela-pro","qty":1}]}}"#.into(),
            request_bytes: 85,
            response_bytes: 142,
            action: CaptureAction::Mitm,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            note: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 2,
            started_at_ms: 1_765_000_108_000,
            local_time: "10:42:06".into(),
            client_ip: "127.0.0.1".into(),
            client_process: Some("curl".into()),
            method: "GET".into(),
            scheme: "https".into(),
            host: "api.github.com".into(),
            path: "/repos/nick2781/vela/releases/latest".into(),
            url: "https://api.github.com/repos/nick2781/vela/releases/latest".into(),
            status: Some(200),
            elapsed_ms: 94,
            request_headers: vec![
                CaptureHeader {
                    name: "Host".into(),
                    value: "api.github.com".into(),
                },
                CaptureHeader {
                    name: "Accept".into(),
                    value: "application/vnd.github+json".into(),
                },
                CaptureHeader {
                    name: "X-GitHub-Api-Version".into(),
                    value: "2022-11-28".into(),
                },
                CaptureHeader {
                    name: "User-Agent".into(),
                    value: "curl/8.7.1".into(),
                },
            ],
            response_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "application/json; charset=utf-8".into(),
                },
                CaptureHeader {
                    name: "x-ratelimit-remaining".into(),
                    value: "59".into(),
                },
                CaptureHeader {
                    name: "etag".into(),
                    value: "W/\"9c42e8a1b7f03d\"".into(),
                },
                CaptureHeader {
                    name: "X-Vela-Debug".into(),
                    value: "inspected".into(),
                },
            ],
            request_body: String::new(),
            response_body: r#"{"tag_name":"v1.0.0","name":"Vela v1.0.0","draft":false,"prerelease":false}"#.into(),
            request_bytes: 0,
            response_bytes: 74,
            action: CaptureAction::Rewritten,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            note: Some("Set Resp Header X-Vela-Debug".into()),
            response_image_base64: None,
            ..CapturedExchange::default()
        },
        CapturedExchange {
            id: 1,
            started_at_ms: 1_765_000_099_000,
            local_time: "10:41:57".into(),
            client_ip: "192.168.1.42".into(),
            client_process: None,
            method: "CONNECT".into(),
            scheme: "https".into(),
            host: "gateway.icloud.com".into(),
            path: ":443".into(),
            url: "https://gateway.icloud.com:443".into(),
            status: Some(200),
            elapsed_ms: 412,
            request_headers: Vec::new(),
            response_headers: Vec::new(),
            request_body: String::new(),
            response_body: String::new(),
            request_bytes: 3420,
            response_bytes: 18940,
            action: CaptureAction::Tunnel,
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            response_image_base64: None,
            note: Some("TLS passthrough (add host to MITM allowlist to inspect body)".into()),
            ..CapturedExchange::default()
        },
    ];
    CaptureSnapshot {
        running: cfg.enabled,
        listen_addr: format!("127.0.0.1:{}", cfg.listen_port),
        lan_addr: Some(format!("192.168.1.24:{}", cfg.listen_port)),
        ca_qr: build_qr(&ca_url),
        ca_url: Some(ca_url),
        ca_fingerprint: "A4:9F:31:7C:8E:02:D5:19".into(),
        config: cfg,
        exchanges,
        pending_breakpoints: Vec::new(),
        rule_packs,
        total_captured: 9,
        last_error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_ca_and_signs_leaf_server_config() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let ca = CaAuthority::load_or_create(dir.path())?;
        assert!(ca.cert_pem.contains("BEGIN CERTIFICATE"));
        let server_cfg = ca.server_config_for("api.example.com")?;
        assert_eq!(
            server_cfg.alpn_protocols,
            vec![b"h2".to_vec(), b"http/1.1".to_vec()]
        );
        // Reload from disk preserves fingerprint
        let reloaded = CaAuthority::load_or_create(dir.path())?;
        assert_eq!(ca.fingerprint, reloaded.fingerprint);
        Ok(())
    }

    #[test]
    fn decodes_masked_and_unmasked_websocket_frames() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let mut decoder = WsFrameDecoder::default();
        let start = Instant::now();
        // Masked client -> server text frame: "hi" with mask [1,2,3,4]
        let masked_frame = [0x81u8, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2];
        decoder.push(&masked_frame, FrameDirection::Outbound, start, &out);
        // Unmasked server -> client text frame: "ok"
        let unmasked_frame = [0x81u8, 0x02, b'o', b'k'];
        decoder.push(&unmasked_frame, FrameDirection::Inbound, start, &out);
        let frames = out.lock().map(|g| g.clone()).unwrap_or_default();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].payload, "hi");
        assert_eq!(frames[0].direction, FrameDirection::Outbound);
        assert_eq!(frames[1].payload, "ok");
        assert_eq!(frames[1].direction, FrameDirection::Inbound);
    }

    #[test]
    fn parses_lsof_client_process_and_simctl_booted_devices() {
        let lsof = "p100\ncvela\np200\ncGoogle\\x20Chrome\n";
        assert_eq!(
            parse_lsof_client_process(lsof).as_deref(),
            Some("Google Chrome")
        );
        let simctl = r#"{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-18-2":[{"udid":"AAA-111","name":"iPhone 16 Pro","state":"Booted"},{"udid":"BBB-222","name":"iPhone 15","state":"Shutdown"}]}}"#;
        let devs = parse_simctl_booted_devices(simctl);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].name, "iPhone 16 Pro");
        assert_eq!(devs[0].udid, "AAA-111");
    }
}
