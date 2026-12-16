use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    HeaderMap, Method, Request, Response, StatusCode,
    body::{Body as HyperBody, Frame as HyperFrame, Incoming},
    header::{HeaderName, HeaderValue},
    service::service_fn,
};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    KeyPair, KeyUsagePurpose, SanType,
};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr},
    path::Path,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use vela_domain::{
    CaptureAction, CaptureConfig, CaptureHeader, GrpcClientRequest, PLUGIN_ROUTING,
    PluginPreferences, ProtobufEndpointMapping, TrafficMatcher,
};
use vela_runtime::{RuntimeEngine, RuntimeOptions, ipc::send_ipc_request_to};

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

/// Encodes `user.v1.GetProfileResponse { user_id: "u_h2", name: "Alice", is_vip: false, quota: 42 }`
/// wrapped in a 5-byte uncompressed gRPC frame.
fn encode_h2_profile_grpc() -> Vec<u8> {
    let mut pb = Vec::new();
    pb.push(0x0a);
    pb.push(4);
    pb.extend_from_slice(b"u_h2");
    pb.push(0x12);
    pb.push(5);
    pb.extend_from_slice(b"Alice");
    pb.push(0x18);
    pb.push(0);
    pb.push(0x20);
    pb.push(42);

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

struct TestTrailersBody {
    data: Option<Bytes>,
    trailers: Option<HeaderMap>,
}

impl TestTrailersBody {
    fn new(data: Vec<u8>, trailers: &[(&str, &str)]) -> Self {
        let mut map = HeaderMap::new();
        for (k, v) in trailers {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                map.append(name, val);
            }
        }
        Self {
            data: (!data.is_empty()).then(|| Bytes::from(data)),
            trailers: (!map.is_empty()).then_some(map),
        }
    }
}

impl HyperBody for TestTrailersBody {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<HyperFrame<Self::Data>, Self::Error>>> {
        if let Some(chunk) = self.data.take() {
            return Poll::Ready(Some(Ok(HyperFrame::data(chunk))));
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

fn sign_loopback_server_config(
    ca_cert_pem: &str,
    ca_key_pem: &str,
    alpn: Vec<Vec<u8>>,
) -> TestResult<Arc<ServerConfig>> {
    let ca_key = KeyPair::from_pem(ca_key_pem)?;
    let ca_cert = build_ca_params().self_signed(&ca_key)?;

    let leaf_key = KeyPair::generate()?;
    let mut params = CertificateParams::new(vec!["127.0.0.1".into()])?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "127.0.0.1");
    params.distinguished_name = dn;
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.subject_alt_names = vec![SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST))];
    let leaf_cert = params.signed_by(&leaf_key, &ca_cert, &ca_key)?;

    let leaf_der = CertificateDer::from(leaf_cert.der().to_vec());
    let ca_der = CertificateDer::from_pem_slice(ca_cert_pem.as_bytes())?;
    let key_der = PrivateKeyDer::from_pem_slice(leaf_key.serialize_pem().as_bytes())?;

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![leaf_der, ca_der], key_der)?;
    cfg.alpn_protocols = alpn;
    Ok(Arc::new(cfg))
}

async fn start_tls_h2_grpc_upstream(server_cfg: Arc<ServerConfig>) -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let acceptor = TlsAcceptor::from(server_cfg);

    tokio::spawn(async move {
        let grpc_payload = encode_h2_profile_grpc();
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            let grpc_payload = grpc_payload.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(stream).await else {
                    return;
                };
                let service = service_fn(move |req: Request<Incoming>| {
                    let grpc_payload = grpc_payload.clone();
                    async move {
                        let path = req.uri().path().to_owned();
                        let canary = req
                            .headers()
                            .get("x-canary")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let _ = req.into_body().collect().await;

                        let resp = if path == "/user.v1.UserService/GetProfile" {
                            let mut builder = Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/grpc");
                            if let Some(c) = canary {
                                builder = builder.header("x-echo-canary", c);
                            }
                            builder
                                .body(TestTrailersBody::new(
                                    grpc_payload,
                                    &[
                                        ("grpc-status", "0"),
                                        ("grpc-message", "ok"),
                                        ("x-grpc-trace", "h2-trailers-ok"),
                                    ],
                                ))
                                .unwrap_or_else(|_| {
                                    Response::new(TestTrailersBody::new(Vec::new(), &[]))
                                })
                        } else {
                            Response::builder()
                                .status(StatusCode::OK)
                                .header("content-type", "application/json")
                                .body(TestTrailersBody::new(
                                    br#"{"protocol":"h2","ok":true}"#.to_vec(),
                                    &[("x-h2-trailer", "preserved")],
                                ))
                                .unwrap_or_else(|_| {
                                    Response::new(TestTrailersBody::new(Vec::new(), &[]))
                                })
                        };
                        Ok::<_, std::convert::Infallible>(resp)
                    }
                });
                let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(tls), service)
                    .await;
            });
        }
    });

    Ok(port)
}

async fn start_tls_h1_only_upstream(server_cfg: Arc<ServerConfig>) -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let acceptor = TlsAcceptor::from(server_cfg);

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(stream).await else {
                    return;
                };
                let service = service_fn(|_req: Request<Incoming>| async move {
                    let resp = Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Full::new(Bytes::from_static(
                            br#"{"upstream":"http1-fallback"}"#,
                        )))
                        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
                    Ok::<_, std::convert::Infallible>(resp)
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(tls), service)
                    .await;
            });
        }
    });

    Ok(port)
}

async fn start_http1_upstream(hits: Arc<AtomicUsize>) -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let hits = hits.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                hits.fetch_add(1, Ordering::SeqCst);
                let body = br#"{"source":"upstream"}"#;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    Ok(port)
}

struct H2ClientResponse {
    status: u16,
    headers: HeaderMap,
    trailers: HeaderMap,
    body: Vec<u8>,
}

async fn send_h2_over_mitm_proxy(
    proxy_port: u16,
    upstream_port: u16,
    ca_cert_pem: &str,
    method: Method,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Vec<u8>,
) -> TestResult<H2ClientResponse> {
    let mut tcp = TcpStream::connect(("127.0.0.1", proxy_port)).await?;
    let connect = format!(
        "CONNECT 127.0.0.1:{upstream_port} HTTP/1.1\r\nHost: 127.0.0.1:{upstream_port}\r\n\r\n"
    );
    tcp.write_all(connect.as_bytes()).await?;
    tcp.flush().await?;

    let mut resp_buf = [0u8; 1024];
    let n = tcp.read(&mut resp_buf).await?;
    let head = String::from_utf8_lossy(&resp_buf[..n]);
    if !head.contains("200") {
        return Err(format!("CONNECT failed: {head}").into());
    }

    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_slice(ca_cert_pem.as_bytes())?)?;
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut client_cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    client_cfg.alpn_protocols = vec![b"h2".to_vec()];

    let connector = TlsConnector::from(Arc::new(client_cfg));
    let server_name = ServerName::try_from("127.0.0.1".to_owned())?;
    let tls = connector.connect(server_name, tcp).await?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2") {
        return Err("MITM server did not negotiate h2 ALPN".into());
    }

    let (mut sender, conn) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
        .handshake(TokioIo::new(tls))
        .await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let uri = format!("https://127.0.0.1:{upstream_port}{path}");
    let mut builder = Request::builder().method(method).uri(uri);
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let req = builder.body(Full::new(Bytes::from(body)))?;
    let resp = sender.send_request(req).await?;
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let collected = resp.into_body().collect().await?;
    let trailers = collected.trailers().cloned().unwrap_or_default();
    let body = collected.to_bytes().to_vec();
    Ok(H2ClientResponse {
        status,
        headers,
        trailers,
        body,
    })
}

async fn wait_for_file(path: &Path) -> TestResult {
    for _ in 0..80 {
        if path.exists() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("file did not appear: {}", path.display()).into())
}

async fn wait_for_capture_count(
    handle: &vela_runtime::RuntimeHandle,
    min_count: usize,
) -> Vec<vela_domain::CapturedExchange> {
    for _ in 0..80 {
        let snap = handle.capture.borrow().clone();
        if snap.exchanges.len() >= min_count {
            return snap.exchanges.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    handle.capture.borrow().exchanges.clone()
}

#[tokio::test]
async fn live_e2e_http2_and_grpc_mitm_with_trailers() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    let proto_dir = dir.path().join("protos");
    std::fs::create_dir_all(&proto_dir)?;
    std::fs::write(proto_dir.join("user.proto"), SAMPLE_PROTO)?;

    let capture_port = free_local_port()?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: Some(data_home.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    let sock = data_home.join("vela-ctl.sock");
    wait_for_file(&sock).await?;

    let ca_cert_path = data_home.join("ca").join("vela-root-ca.pem");
    let ca_key_path = data_home.join("ca").join("vela-root-ca-key.pem");
    wait_for_file(&ca_cert_path).await?;
    wait_for_file(&ca_key_path).await?;
    let ca_cert_pem = std::fs::read_to_string(&ca_cert_path)?;
    let ca_key_pem = std::fs::read_to_string(&ca_key_path)?;

    let h2_server_cfg =
        sign_loopback_server_config(&ca_cert_pem, &ca_key_pem, vec![b"h2".to_vec()])?;
    let h2_upstream_port = start_tls_h2_grpc_upstream(h2_server_cfg).await?;

    let h1_server_cfg =
        sign_loopback_server_config(&ca_cert_pem, &ca_key_pem, vec![b"http/1.1".to_vec()])?;
    let h1_upstream_port = start_tls_h1_only_upstream(h1_server_cfg).await?;

    handle
        .update_capture_config(CaptureConfig {
            enabled: true,
            mitm_enabled: true,
            takeover_system_proxy: false,
            listen_port: capture_port,
            mitm_hosts: vec!["127.0.0.1".into()],
            ..Default::default()
        })
        .await?;

    let pb_snap = handle
        .protobuf_add_dir(proto_dir.to_string_lossy().into_owned())
        .await?;
    assert!(
        pb_snap.protobuf_error.is_none(),
        "proto error: {:?}",
        pb_snap.protobuf_error
    );
    handle
        .protobuf_add_mapping(ProtobufEndpointMapping {
            id: "user-get-profile".into(),
            matcher: TrafficMatcher {
                path: Some("*/user.v1.UserService/GetProfile*".into()),
                ..Default::default()
            },
            request_type: Some("user.v1.GetProfileRequest".into()),
            response_type: Some("user.v1.GetProfileResponse".into()),
        })
        .await?;

    // 1. Live HTTP/2 gRPC MITM capture with response trailers & Protobuf decoding
    let grpc_resp = send_h2_over_mitm_proxy(
        capture_port,
        h2_upstream_port,
        &ca_cert_pem,
        Method::POST,
        "/user.v1.UserService/GetProfile",
        &[("content-type", "application/grpc"), ("te", "trailers")],
        vec![0, 0, 0, 0, 0],
    )
    .await?;
    assert_eq!(grpc_resp.status, 200);
    assert_eq!(
        grpc_resp
            .trailers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok()),
        Some("0")
    );
    assert_eq!(
        grpc_resp
            .trailers
            .get("grpc-message")
            .and_then(|v| v.to_str().ok()),
        Some("ok")
    );
    assert_eq!(
        grpc_resp
            .trailers
            .get("x-grpc-trace")
            .and_then(|v| v.to_str().ok()),
        Some("h2-trailers-ok")
    );

    let exs_1 = wait_for_capture_count(&handle, 1).await;
    let ex_grpc = exs_1.first().ok_or("missing captured gRPC H2 exchange")?;
    assert_eq!(ex_grpc.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_grpc.protocol_tag.as_deref(), Some("gRPC"));
    assert_eq!(ex_grpc.action, CaptureAction::Mitm);
    assert_eq!(
        ex_grpc.decoded_response_type.as_deref(),
        Some("user.v1.GetProfileResponse")
    );
    let decoded_grpc: Value = serde_json::from_str(
        ex_grpc
            .decoded_response_body
            .as_deref()
            .ok_or("missing decoded gRPC response")?,
    )?;
    assert_eq!(decoded_grpc["userId"], json!("u_h2"));
    assert_eq!(decoded_grpc["name"], json!("Alice"));
    assert_eq!(decoded_grpc["quota"], json!(42));
    assert!(
        ex_grpc
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("grpc-status") && t.value == "0")
    );
    assert!(
        ex_grpc
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("grpc-message") && t.value == "ok")
    );
    assert!(
        ex_grpc
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("x-grpc-trace") && t.value == "h2-trailers-ok")
    );

    // 2. Non-gRPC HTTP/2 exchange -> protocol_tag == "H2" + trailer preserved
    let h2_resp = send_h2_over_mitm_proxy(
        capture_port,
        h2_upstream_port,
        &ca_cert_pem,
        Method::GET,
        "/h2/echo",
        &[],
        Vec::new(),
    )
    .await?;
    assert_eq!(h2_resp.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&h2_resp.body)?,
        json!({"protocol": "h2", "ok": true})
    );
    assert_eq!(
        h2_resp
            .trailers
            .get("x-h2-trailer")
            .and_then(|v| v.to_str().ok()),
        Some("preserved")
    );
    let exs_2 = wait_for_capture_count(&handle, 2).await;
    let ex_h2 = exs_2.first().ok_or("missing captured H2 exchange")?;
    assert_eq!(ex_h2.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_h2.protocol_tag.as_deref(), Some("H2"));
    assert!(
        ex_h2
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("x-h2-trailer") && t.value == "preserved")
    );

    // 3. YAML Rule Pack (request header + Protobuf json_patch + response delay_ms) over H2 gRPC MITM
    let yaml_pack = r#"version: 1
name: h2-grpc-rewrite
enabled: true
priority: 10
rules:
  - id: inject-canary-h2
    match:
      path: "*/user.v1.UserService/GetProfile*"
    request:
      set_headers:
        x-canary: "h2-rule"
  - id: patch-grpc-vip-and-delay
    match:
      path: "*/user.v1.UserService/GetProfile*"
    response:
      delay_ms: 80
      json_patch:
        isVip: true
        quota: 777
"#;
    send_ipc_request_to(
        &sock,
        "rules.apply",
        json!({ "yaml": yaml_pack, "ephemeral": true, "ttl_secs": 300 }),
    )
    .await?;

    let started = Instant::now();
    let patched_resp = send_h2_over_mitm_proxy(
        capture_port,
        h2_upstream_port,
        &ca_cert_pem,
        Method::POST,
        "/user.v1.UserService/GetProfile",
        &[("content-type", "application/grpc"), ("te", "trailers")],
        vec![0, 0, 0, 0, 0],
    )
    .await?;
    let elapsed_ms = started.elapsed().as_millis();
    assert!(
        elapsed_ms >= 70,
        "expected response.delay_ms >= 70ms, got {elapsed_ms}ms"
    );
    assert_eq!(patched_resp.status, 200);
    assert_eq!(
        patched_resp
            .headers
            .get("x-echo-canary")
            .and_then(|v| v.to_str().ok()),
        Some("h2-rule")
    );
    assert_eq!(
        patched_resp
            .trailers
            .get("grpc-status")
            .and_then(|v| v.to_str().ok()),
        Some("0")
    );
    let wire_decoded = handle
        .protobuf_decode_sample(Some("user.v1.GetProfileResponse".into()), patched_resp.body)
        .await?;
    assert_eq!(wire_decoded["json"]["isVip"], json!(true));
    assert_eq!(wire_decoded["json"]["quota"], json!(777));

    let exs_3 = wait_for_capture_count(&handle, 3).await;
    let ex_patched = exs_3.first().ok_or("missing rewritten H2 gRPC exchange")?;
    assert_eq!(ex_patched.action, CaptureAction::Rewritten);
    assert_eq!(ex_patched.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_patched.protocol_tag.as_deref(), Some("gRPC"));
    assert!(
        ex_patched
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("grpc-status") && t.value == "0")
    );

    // 4. Downstream H2 -> Upstream HTTP/1.1 automatic fallback
    let h1_fallback_resp = send_h2_over_mitm_proxy(
        capture_port,
        h1_upstream_port,
        &ca_cert_pem,
        Method::GET,
        "/h1-fallback",
        &[],
        Vec::new(),
    )
    .await?;
    assert_eq!(h1_fallback_resp.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&h1_fallback_resp.body)?,
        json!({"upstream": "http1-fallback"})
    );
    let exs_4 = wait_for_capture_count(&handle, 4).await;
    let ex_fallback = exs_4.first().ok_or("missing H2->H1 fallback exchange")?;
    assert_eq!(ex_fallback.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_fallback.protocol_tag.as_deref(), Some("H2"));

    handle.shutdown().await;
    Ok(())
}

/// Encodes `user.v1.GetProfileResponse { user_id, name: "Alice", is_vip: true, quota: 88 }`
/// wrapped in a 5-byte uncompressed gRPC frame.
fn encode_profile_response_for_user(user_id: &str) -> Vec<u8> {
    let mut pb = Vec::new();
    pb.push(0x0a);
    pb.push(user_id.len() as u8);
    pb.extend_from_slice(user_id.as_bytes());
    pb.push(0x12);
    pb.push(5);
    pb.extend_from_slice(b"Alice");
    pb.push(0x18);
    pb.push(1);
    pb.push(0x20);
    pb.push(88);

    let mut frame = Vec::with_capacity(5 + pb.len());
    frame.push(0u8);
    frame.extend_from_slice(&(pb.len() as u32).to_be_bytes());
    frame.extend_from_slice(&pb);
    frame
}

/// Extracts string field #1 (`user_id`) from a 5-byte gRPC frame carrying `GetProfileRequest`.
fn extract_grpc_request_user_id(frame: &[u8]) -> Option<String> {
    if frame.len() < 5 {
        return None;
    }
    let len = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]) as usize;
    let payload = frame.get(5..5 + len)?;
    if payload.len() >= 2 && payload[0] == 0x0a {
        let str_len = payload[1] as usize;
        let bytes = payload.get(2..2 + str_len)?;
        return std::str::from_utf8(bytes).ok().map(str::to_owned);
    }
    None
}

async fn start_grpc_echo_server(server_cfg: Option<Arc<ServerConfig>>) -> TestResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let acceptor = server_cfg.map(TlsAcceptor::from);

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let make_service = || {
                    service_fn(|req: Request<Incoming>| async move {
                        let meta = req
                            .headers()
                            .get("x-client-meta")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_owned();
                        let body = req
                            .into_body()
                            .collect()
                            .await
                            .map(|c| c.to_bytes().to_vec())
                            .unwrap_or_default();
                        let user_id =
                            extract_grpc_request_user_id(&body).unwrap_or_else(|| "missing".into());
                        let reply_frame = encode_profile_response_for_user(&user_id);
                        let resp = Response::builder()
                            .status(StatusCode::OK)
                            .header("content-type", "application/grpc")
                            .header("x-echo-meta", meta)
                            .body(TestTrailersBody::new(
                                reply_frame,
                                &[
                                    ("grpc-status", "0"),
                                    ("grpc-message", "ok"),
                                    ("x-server-trailer", "native-client"),
                                ],
                            ))
                            .unwrap_or_else(|_| {
                                Response::new(TestTrailersBody::new(Vec::new(), &[]))
                            });
                        Ok::<_, std::convert::Infallible>(resp)
                    })
                };

                if let Some(acc) = acceptor {
                    let Ok(tls) = acc.accept(stream).await else {
                        return;
                    };
                    let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(tls), make_service())
                        .await;
                } else {
                    let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                        .serve_connection(TokioIo::new(stream), make_service())
                        .await;
                }
            });
        }
    });

    Ok(port)
}

#[tokio::test]
async fn live_e2e_grpc_client_tls_h2_and_h2c_and_session_archive() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    let proto_dir = dir.path().join("protos");
    std::fs::create_dir_all(&proto_dir)?;
    std::fs::write(proto_dir.join("user.proto"), SAMPLE_PROTO)?;

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: Some(data_home.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    let sock = data_home.join("vela-ctl.sock");
    wait_for_file(&sock).await?;

    let ca_cert_path = data_home.join("ca").join("vela-root-ca.pem");
    let ca_key_path = data_home.join("ca").join("vela-root-ca-key.pem");
    wait_for_file(&ca_cert_path).await?;
    wait_for_file(&ca_key_path).await?;
    let ca_cert_pem = std::fs::read_to_string(&ca_cert_path)?;
    let ca_key_pem = std::fs::read_to_string(&ca_key_path)?;

    handle
        .protobuf_add_dir(proto_dir.to_string_lossy().into_owned())
        .await?;

    // 1. Verify .proto gRPC method listing & sample JSON generation
    let methods = handle.list_grpc_methods().await?;
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].service, "user.v1.UserService");
    assert_eq!(methods[0].method, "GetProfile");
    let sample_val: Value = serde_json::from_str(&methods[0].sample_request_json)?;
    assert!(sample_val.get("userId").is_some());

    // 2. Live TLS+ALPN h2 gRPC client call
    let tls_cfg = sign_loopback_server_config(&ca_cert_pem, &ca_key_pem, vec![b"h2".to_vec()])?;
    let tls_port = start_grpc_echo_server(Some(tls_cfg)).await?;
    let ex_tls = handle
        .invoke_grpc_client(GrpcClientRequest {
            endpoint: format!("https://127.0.0.1:{tls_port}"),
            service: "user.v1.UserService".into(),
            method: "GetProfile".into(),
            headers: vec![CaptureHeader {
                name: "x-client-meta".into(),
                value: "tls-wave2".into(),
            }],
            body_json: r#"{"userId":"u_tls_99"}"#.into(),
            timeout_ms: Some(5_000),
        })
        .await?;
    assert_eq!(ex_tls.status, Some(200));
    assert_eq!(ex_tls.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_tls.protocol_tag.as_deref(), Some("gRPC"));
    assert!(
        ex_tls
            .response_headers
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case("x-echo-meta") && h.value == "tls-wave2")
    );
    assert!(
        ex_tls
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("grpc-status") && t.value == "0")
    );
    assert!(
        ex_tls
            .response_trailers
            .iter()
            .any(|t| t.name.eq_ignore_ascii_case("x-server-trailer") && t.value == "native-client")
    );
    let tls_json: Value = serde_json::from_str(
        ex_tls
            .decoded_response_body
            .as_deref()
            .ok_or("missing decoded TLS gRPC response")?,
    )?;
    assert_eq!(tls_json["userId"], json!("u_tls_99"));
    assert_eq!(tls_json["name"], json!("Alice"));
    assert_eq!(tls_json["isVip"], json!(true));
    assert_eq!(tls_json["quota"], json!(88));

    // 3. Live plaintext HTTP/2 (h2c) gRPC client call
    let h2c_port = start_grpc_echo_server(None).await?;
    let ex_h2c = handle
        .invoke_grpc_client(GrpcClientRequest {
            endpoint: format!("http://127.0.0.1:{h2c_port}"),
            service: "user.v1.UserService".into(),
            method: "GetProfile".into(),
            headers: vec![CaptureHeader {
                name: "x-client-meta".into(),
                value: "h2c-wave2".into(),
            }],
            body_json: r#"{"userId":"u_h2c_77"}"#.into(),
            timeout_ms: Some(5_000),
        })
        .await?;
    assert_eq!(ex_h2c.status, Some(200));
    assert_eq!(ex_h2c.http_version.as_deref(), Some("HTTP/2"));
    assert_eq!(ex_h2c.protocol_tag.as_deref(), Some("gRPC"));
    let h2c_json: Value = serde_json::from_str(
        ex_h2c
            .decoded_response_body
            .as_deref()
            .ok_or("missing decoded h2c gRPC response")?,
    )?;
    assert_eq!(h2c_json["userId"], json!("u_h2c_77"));

    // 4. `.vela` Capture Session Archive export -> clear -> import round-trip
    let captured_before = wait_for_capture_count(&handle, 2).await;
    assert_eq!(captured_before.len(), 2);
    let session_path = dir.path().join("demo.vela");
    handle
        .export_session(session_path.clone(), captured_before.clone())
        .await?;
    handle.clear_captures();
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(handle.capture.borrow().exchanges.is_empty());

    let imported_count = handle.import_session(session_path).await?;
    assert_eq!(imported_count, 2);
    let restored = wait_for_capture_count(&handle, 2).await;
    assert_eq!(restored.len(), 2);
    assert!(restored.iter().any(|e| {
        e.http_version.as_deref() == Some("HTTP/2")
            && e.response_trailers
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case("grpc-status") && t.value == "0")
            && e.decoded_response_body
                .as_deref()
                .is_some_and(|b| b.contains("u_tls_99"))
    }));

    // 5. Built-in official Rust plugins + external plugin diagnostics via RuntimeHandle
    let snap_before = handle.settings.borrow().plugins.clone();
    assert!(snap_before.plugins.len() >= 9);
    for id in [
        vela_domain::PLUGIN_CAPTURE,
        vela_domain::PLUGIN_ROUTING,
        vela_domain::PLUGIN_DIAGNOSTICS,
        vela_domain::PLUGIN_YAML_RULES,
        vela_domain::PLUGIN_PROTOBUF,
        vela_domain::PLUGIN_SSE,
        vela_domain::PLUGIN_JWT,
        vela_domain::PLUGIN_GRAPHQL,
        vela_domain::PLUGIN_TOOLBOX,
    ] {
        let p = snap_before
            .plugins
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| format!("missing built-in plugin {id}"))?;
        assert!(p.official);
        assert!(!p.ui_surfaces.is_empty());
    }

    let (builtin_jwt, _) = handle
        .install_official_plugin("jwt-inspector".into())
        .await?;
    assert_eq!(builtin_jwt.id, vela_domain::PLUGIN_JWT);
    assert!(builtin_jwt.official);

    // Scaffold and install a custom shell external plugin to verify live diagnostics telemetry
    let ext_work = tempfile::tempdir()?;
    let ext_dir = vela_plugin::scaffold_plugin(ext_work.path(), "e2e-shell-ext", "shell")?;
    let (ext_info, _) = handle.install_external_plugin(ext_dir, false).await?;
    assert_eq!(ext_info.id, "ext.e2e-shell-ext");
    assert!(!ext_info.official);
    let test_res = handle
        .test_external_plugin(
            "ext.e2e-shell-ext".into(),
            "decode_payload".into(),
            json!({
                "content_type": "application/x-custom",
                "payload_base64": "aGVsbG8="
            }),
        )
        .await?;
    assert_eq!(test_res["ok"], json!(true));
    let snap = handle.settings.borrow().plugins.clone();
    let ext_after = snap
        .plugins
        .iter()
        .find(|p| p.id == "ext.e2e-shell-ext")
        .ok_or("missing e2e-shell-ext in plugin snapshot")?;
    assert_eq!(ext_after.invocations, 1);
    assert!(ext_after.last_duration_ms.is_some());

    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn live_e2e_yaml_map_local_and_delay_ms() -> TestResult {
    let dir = tempfile::tempdir()?;
    let data_home = dir.path().to_path_buf();

    let mut prefs = PluginPreferences::default();
    prefs.set_enabled(PLUGIN_ROUTING, false);
    std::fs::write(
        data_home.join("plugins.json"),
        serde_json::to_vec_pretty(&prefs)?,
    )?;

    let html_fixture = dir.path().join("override.html");
    std::fs::write(&html_fixture, "<html><body>Mapped Locally</body></html>")?;
    let svg_fixture = dir.path().join("icon.svg");
    std::fs::write(&svg_fixture, "<svg><circle r=\"5\"/></svg>")?;

    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let upstream_port = start_http1_upstream(upstream_hits.clone()).await?;
    let capture_port = free_local_port()?;

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: false,
        data_home: Some(data_home.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    let sock = data_home.join("vela-ctl.sock");
    wait_for_file(&sock).await?;

    handle
        .update_capture_config(CaptureConfig {
            enabled: true,
            mitm_enabled: false,
            takeover_system_proxy: false,
            listen_port: capture_port,
            ..Default::default()
        })
        .await?;

    let yaml_pack = format!(
        r#"version: 1
name: map-local-and-delay
enabled: true
priority: 10
rules:
  - id: map-local-html
    match:
      path: "/local-page"
    map_local:
      path: "{}"
      status: 201
      delay_ms: 90
  - id: mock-file-svg
    match:
      path: "/local-icon"
    mock:
      file: "{}"
      delay_ms: 70
  - id: slow-upstream
    match:
      path: "/upstream-delayed"
    response:
      delay_ms: 90
      set_headers:
        X-Slow-Rule: "true"
"#,
        html_fixture.display(),
        svg_fixture.display()
    );

    send_ipc_request_to(
        &sock,
        "rules.apply",
        json!({ "yaml": yaml_pack, "ephemeral": true, "ttl_secs": 300 }),
    )
    .await?;

    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::http(format!(
            "http://127.0.0.1:{capture_port}"
        ))?)
        .timeout(Duration::from_secs(5))
        .build()?;

    // 1. map_local serves HTML file with auto MIME + status 201 + delay_ms, never hits upstream
    let t0 = Instant::now();
    let resp_html = client
        .get(format!("http://127.0.0.1:{upstream_port}/local-page"))
        .send()
        .await?;
    let elapsed_html = t0.elapsed().as_millis();
    assert!(
        elapsed_html >= 80,
        "expected map_local delay >= 80ms, got {elapsed_html}ms"
    );
    assert_eq!(resp_html.status(), 201);
    assert_eq!(
        resp_html
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        resp_html.text().await?,
        "<html><body>Mapped Locally</body></html>"
    );
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 0);

    // 2. mock.file serves SVG file with auto MIME + delay_ms, never hits upstream
    let t1 = Instant::now();
    let resp_svg = client
        .get(format!("http://127.0.0.1:{upstream_port}/local-icon"))
        .send()
        .await?;
    let elapsed_svg = t1.elapsed().as_millis();
    assert!(
        elapsed_svg >= 60,
        "expected mock.file delay >= 60ms, got {elapsed_svg}ms"
    );
    assert_eq!(resp_svg.status(), 200);
    assert_eq!(
        resp_svg
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/svg+xml")
    );
    assert_eq!(resp_svg.text().await?, "<svg><circle r=\"5\"/></svg>");
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 0);

    // 3. response.delay_ms slows live upstream response & sets header
    let t2 = Instant::now();
    let resp_slow = client
        .get(format!("http://127.0.0.1:{upstream_port}/upstream-delayed"))
        .send()
        .await?;
    let elapsed_slow = t2.elapsed().as_millis();
    assert!(
        elapsed_slow >= 80,
        "expected response.delay_ms >= 80ms, got {elapsed_slow}ms"
    );
    assert_eq!(resp_slow.status(), 200);
    assert_eq!(
        resp_slow
            .headers()
            .get("x-slow-rule")
            .and_then(|v| v.to_str().ok()),
        Some("true")
    );
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    let exs = wait_for_capture_count(&handle, 3).await;
    assert_eq!(exs[0].action, CaptureAction::Rewritten);
    assert_eq!(exs[1].action, CaptureAction::Mocked);
    assert_eq!(exs[2].action, CaptureAction::Mocked);

    handle.shutdown().await;
    Ok(())
}
