use flate2::read::GzDecoder;
use qrcode::{Color, QrCode};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use reqwest::Client;
use rustls::ServerConfig;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::{
    collections::{HashMap, VecDeque},
    io::Read as _,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{oneshot, watch},
};
use tokio_rustls::TlsAcceptor;
use vela_domain::{
    CAPTURE_CAPACITY, CaptureAction, CaptureConfig, CaptureHeader, CaptureSnapshot,
    CapturedExchange, MAX_CAPTURED_BODY_BYTES, RewriteKind, VelaError, glob_match,
    host_matches_mitm,
};

struct CaAuthority {
    cert_pem: String,
    key_pem: String,
    fingerprint: String,
    leaf_cache: Mutex<HashMap<String, Arc<ServerConfig>>>,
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
        })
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
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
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
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    socket
        .connect((Ipv4Addr::new(192, 0, 2, 1), 9))
        .await
        .ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() => Some(ip),
        _ => None,
    }
}

pub(super) struct SharedState {
    config: RwLock<CaptureConfig>,
    exchanges: Mutex<VecDeque<CapturedExchange>>,
    next_id: AtomicU64,
    upstream_port: AtomicU64,
    ca: Arc<CaAuthority>,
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
            total_captured,
            last_error,
        }));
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
    pub(super) fn new(data_dir: &Path, tx: watch::Sender<Arc<CaptureSnapshot>>) -> Self {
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
            }),
        );
        let state = Arc::new(SharedState {
            config: RwLock::new(config),
            exchanges: Mutex::new(VecDeque::new()),
            next_id: AtomicU64::new(0),
            upstream_port: AtomicU64::new(0),
            ca,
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

    pub(super) fn ca_cert_path(&self) -> PathBuf {
        self.data_dir.join("ca").join("vela-root-ca.pem")
    }

    pub(super) fn replay_state(&self) -> Arc<SharedState> {
        self.state.clone()
    }

    pub(super) fn set_upstream_port(&self, port: u16) {
        self.state
            .upstream_port
            .store(u64::from(port), Ordering::Relaxed);
    }

    pub(super) async fn sync_startup(&mut self) {
        let enabled = self.state.config.read().map(|c| c.enabled).unwrap_or(false);
        if enabled {
            let _ = self.start().await;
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
                self.state.publish();
            }
        } else {
            self.stop();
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
        let lan_ip = detect_lan_ipv4().await;
        let lan_addr = lan_ip.map(|ip| format!("{ip}:{actual_port}"));
        let ca_url = lan_ip
            .map(|ip| format!("http://{ip}:{actual_port}/ca"))
            .or_else(|| Some(format!("http://127.0.0.1:{actual_port}/ca")));
        let ca_qr = ca_url.as_deref().map(build_qr).unwrap_or_default();

        if let Ok(mut guard) = self.state.listen_addr.lock() {
            *guard = format!("127.0.0.1:{actual_port}");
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
            handle_mitm_tls(stream, &client_ip, &host, port, state).await
        } else {
            handle_raw_tunnel(stream, &client_ip, &host, port, state).await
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

        let body_bytes = read_body(&mut reader, &headers).await?;
        let mut stream = reader.into_inner();
        let url = if target.starts_with("http://") || target.starts_with("https://") {
            target.clone()
        } else {
            format!("http://{host_header}{target}")
        };
        let (host, path) = split_url_host_path(&url, &host_header, &target);
        execute_http_exchange(
            &mut stream,
            HttpExchangeInput {
                client_ip: &client_ip,
                scheme: "http",
                method,
                host,
                path,
                url,
                headers,
                body: body_bytes,
                default_action: CaptureAction::Passthrough,
            },
            &state,
        )
        .await
    }
}

async fn handle_mitm_tls(
    stream: TcpStream,
    client_ip: &str,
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
    let mut reader = BufReader::new(tls_stream);

    // Handle up to 16 keep-alive requests on one MITM TLS connection.
    for _ in 0..16 {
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
        execute_http_exchange(
            reader.get_mut(),
            HttpExchangeInput {
                client_ip,
                scheme: "https",
                method,
                host: host.to_owned(),
                path,
                url,
                headers,
                body,
                default_action: CaptureAction::Mitm,
            },
            &state,
        )
        .await?;
        if !keep_alive {
            break;
        }
    }
    Ok(())
}

struct HttpExchangeInput<'a> {
    client_ip: &'a str,
    scheme: &'a str,
    method: String,
    host: String,
    path: String,
    url: String,
    headers: Vec<CaptureHeader>,
    body: Vec<u8>,
    default_action: CaptureAction,
}

async fn execute_http_exchange<S: AsyncWrite + Unpin>(
    writer: &mut S,
    input: HttpExchangeInput<'_>,
    state: &Arc<SharedState>,
) -> Result<(), VelaError> {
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
            )
            .await?;
            state.record(CapturedExchange {
                id: 0,
                started_at_ms,
                local_time,
                client_ip: input.client_ip.to_owned(),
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
                note: Some("Simulated packet drop".into()),
            });
            return Ok(());
        }
    }

    // 2. Map Local / Mock Response check
    if let Some(mock) = config
        .mock_rules
        .iter()
        .find(|rule| rule.enabled && glob_match(&rule.url_pattern, &input.url))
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
        )
        .await?;
        state.record(CapturedExchange {
            id: 0,
            started_at_ms,
            local_time,
            client_ip: input.client_ip.to_owned(),
            method: input.method,
            scheme: input.scheme.to_owned(),
            host: input.host,
            path: input.path,
            url: input.url,
            status: Some(mock.status_code),
            elapsed_ms: start.elapsed().as_millis() as u64,
            request_headers: input.headers,
            response_headers: resp_headers,
            request_body: decode_preview(&input.body, None),
            response_body: truncate_str(&mock.body),
            request_bytes: input.body.len(),
            response_bytes: body_bytes.len(),
            action: CaptureAction::Mocked,
            note: Some(format!("Map Local: {}", mock.url_pattern)),
        });
        return Ok(());
    }

    // 3. Apply Rewrite rules (URL redirect / request headers / response headers)
    let mut final_url = input.url.clone();
    let mut req_headers = input.headers;
    let mut extra_resp_headers: Vec<(String, String)> = Vec::new();
    let mut rewritten = false;
    let mut rewrite_note = None;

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

    // 4. Forward upstream via Mihomo mixed port (so all Mihomo rules apply!)
    let upstream_port = state.upstream_port.load(Ordering::Relaxed) as u16;
    let mut client_builder = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20));
    if upstream_port != 0
        && let Ok(proxy) = reqwest::Proxy::all(format!("http://127.0.0.1:{upstream_port}"))
    {
        client_builder = client_builder.proxy(proxy);
    }
    let client = client_builder.build().map_err(|_| VelaError::Transport)?;
    let req_method =
        reqwest::Method::from_bytes(input.method.as_bytes()).unwrap_or(reqwest::Method::GET);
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
    if !input.body.is_empty() {
        req_builder = req_builder.body(input.body.clone());
    }

    let (status_code, mut resp_headers, resp_bytes) = match req_builder.send().await {
        Ok(resp) => {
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
            let bytes = resp.bytes().await.unwrap_or_default().to_vec();
            (status, headers, bytes)
        }
        Err(err) => {
            let msg = format!("Vela capture upstream error: {err}").into_bytes();
            let headers = vec![CaptureHeader {
                name: "Content-Type".into(),
                value: "text/plain; charset=utf-8".into(),
            }];
            (502, headers, msg)
        }
    };

    for (name, value) in extra_resp_headers {
        upsert_header(&mut resp_headers, &name, &value);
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
    )
    .await?;

    let response_body = {
        let content_encoding = resp_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
            .map(|h| h.value.as_str());
        decode_preview(&resp_bytes, content_encoding)
    };
    let request_body = {
        let req_encoding = req_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-encoding"))
            .map(|h| h.value.as_str());
        decode_preview(&input.body, req_encoding)
    };

    let action = if rewritten {
        CaptureAction::Rewritten
    } else if throttled {
        CaptureAction::Throttled
    } else {
        input.default_action
    };

    state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: input.client_ip.to_owned(),
        method: input.method,
        scheme: input.scheme.to_owned(),
        host: input.host,
        path: input.path,
        url: final_url,
        status: Some(status_code),
        elapsed_ms: start.elapsed().as_millis() as u64,
        request_headers: req_headers,
        response_headers: resp_headers,
        request_body,
        response_body,
        request_bytes: input.body.len(),
        response_bytes: resp_bytes.len(),
        action,
        note: rewrite_note,
    });
    Ok(())
}

async fn handle_raw_tunnel(
    mut client: TcpStream,
    client_ip: &str,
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
        note: Some("TLS passthrough (add host to MITM allowlist to inspect body)".into()),
    });
    Ok(())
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
    write_http_response(stream, 200, &headers, html.as_bytes(), 0).await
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
    write_http_response(stream, 200, &headers, cert_pem.as_bytes(), 0).await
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
    write_http_response(stream, 200, &headers, &der, 0).await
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
            note: Some(format!("Replayed · Map Local: {}", mock.url_pattern)),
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
    let is_https = exchange.scheme == "https";
    let recorded = state.record(CapturedExchange {
        id: 0,
        started_at_ms,
        local_time,
        client_ip: "127.0.0.1".into(),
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
        note: Some("Replayed from Vela".into()),
    });
    Ok(recorded)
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

pub(super) fn demo_snapshot(config: Option<CaptureConfig>) -> CaptureSnapshot {
    let mut cfg = config.unwrap_or_default();
    cfg.enabled = true;
    if cfg.mock_rules.is_empty() {
        cfg.mock_rules.push(vela_domain::MockRule {
            id: "demo-mock-1".into(),
            enabled: true,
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
            url_pattern: "*api.github.com*".into(),
            kind: RewriteKind::SetResponseHeader {
                name: "X-Vela-Debug".into(),
                value: "inspected".into(),
            },
        });
    }
    let ca_url = "http://192.168.1.24:9098/ca".to_owned();
    let exchanges = vec![
        CapturedExchange {
            id: 4,
            started_at_ms: 1_765_000_120_000,
            local_time: "10:42:18".into(),
            client_ip: "192.168.1.42".into(),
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
            response_body: r#"{"beta_capture":true,"mobile_inspector":"enabled","rollout_pct":100,"source":"vela-map-local"}"#.into(),
            request_bytes: 0,
            response_bytes: 118,
            action: CaptureAction::Mocked,
            note: Some("Map Local: */v1/feature-flags*".into()),
        },
        CapturedExchange {
            id: 3,
            started_at_ms: 1_765_000_114_000,
            local_time: "10:42:12".into(),
            client_ip: "192.168.1.42".into(),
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
            note: None,
        },
        CapturedExchange {
            id: 2,
            started_at_ms: 1_765_000_108_000,
            local_time: "10:42:06".into(),
            client_ip: "127.0.0.1".into(),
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
                    value: "Vela/0.6.0 (macOS)".into(),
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
            response_body: r#"{"tag_name":"v0.7.1","name":"Vela v0.7.1","draft":false,"prerelease":false}"#.into(),
            request_bytes: 0,
            response_bytes: 74,
            action: CaptureAction::Rewritten,
            note: Some("Set Resp Header X-Vela-Debug".into()),
        },
        CapturedExchange {
            id: 1,
            started_at_ms: 1_765_000_099_000,
            local_time: "10:41:57".into(),
            client_ip: "192.168.1.42".into(),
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
            note: Some("TLS passthrough (add host to MITM allowlist to inspect body)".into()),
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
        total_captured: 4,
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
        let _server_cfg = ca.server_config_for("api.example.com")?;
        // Reload from disk preserves fingerprint
        let reloaded = CaAuthority::load_or_create(dir.path())?;
        assert_eq!(ca.fingerprint, reloaded.fingerprint);
        Ok(())
    }
}
