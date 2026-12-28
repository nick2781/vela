use bytes::Bytes;
use futures_util::{StreamExt, stream::BoxStream};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request,
    header::{AUTHORIZATION, HeaderValue},
};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap, net::SocketAddr, path::PathBuf, pin::Pin, sync::LazyLock, time::Duration,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{
    client_async_with_config, connect_async_with_config,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};
use vela_domain::*;

pub const MAX_BODY: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ControllerEndpoint {
    Http(url::Url),
    Unix(PathBuf),
    NamedPipe(String),
}

impl ControllerEndpoint {
    pub fn parse(source: &str) -> Result<Self, VelaError> {
        if let Some(path) = source.strip_prefix("unix://") {
            if !std::path::Path::new(path).is_absolute() {
                return Err(VelaError::Configuration("IPC path must be absolute".into()));
            }
            return Ok(Self::Unix(path.into()));
        }
        if let Some(name) = source.strip_prefix("pipe://") {
            if name.is_empty() || name.contains(['/', '\\']) {
                return Err(VelaError::Configuration("invalid named pipe".into()));
            }
            return Ok(Self::NamedPipe(format!(r"\\.\pipe\{name}")));
        }
        let source = if source.contains("://") {
            source.to_string()
        } else {
            format!("http://{source}")
        };
        let url = url::Url::parse(&source)
            .map_err(|_| VelaError::Configuration("invalid controller URL".into()))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(VelaError::Configuration(
                "controller requires an HTTP(S) origin without credentials, query or path".into(),
            ));
        }
        Ok(Self::Http(url))
    }

    pub fn is_local(&self) -> bool {
        match self {
            Self::Unix(_) | Self::NamedPipe(_) => true,
            Self::Http(url) => matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        }
    }

    pub fn to_uri(&self) -> String {
        match self {
            Self::Http(url) => url.to_string(),
            Self::Unix(path) => format!("unix://{}", path.display()),
            Self::NamedPipe(name) => {
                let short = name.strip_prefix(r"\\.\pipe\").unwrap_or(name);
                format!("pipe://{short}")
            }
        }
    }
}

trait TransportIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> TransportIo for T {}
type Io = Pin<Box<dyn TransportIo>>;

#[derive(Clone)]
pub struct EngineClient {
    pub endpoint: ControllerEndpoint,
    http: reqwest::Client,
    authorization: Option<HeaderValue>,
}

impl EngineClient {
    pub fn new(endpoint: ControllerEndpoint, secret: Option<&str>) -> Result<Self, VelaError> {
        let authorization = secret
            .filter(|s| !s.is_empty())
            .map(|secret| {
                let mut header = HeaderValue::from_str(&format!("Bearer {secret}"))
                    .map_err(|_| VelaError::Configuration("invalid secret header".into()))?;
                header.set_sensitive(true);
                Ok(header)
            })
            .transpose()?;
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| VelaError::Transport)?;
        Ok(Self {
            endpoint,
            http,
            authorization,
        })
    }

    async fn ipc(&self) -> Result<Io, VelaError> {
        match &self.endpoint {
            #[cfg(unix)]
            ControllerEndpoint::Unix(path) => tokio::net::UnixStream::connect(path)
                .await
                .map(|stream| Box::pin(stream) as Io)
                .map_err(|_| VelaError::Transport),
            #[cfg(windows)]
            ControllerEndpoint::NamedPipe(path) => {
                tokio::net::windows::named_pipe::ClientOptions::new()
                    .open(path)
                    .map(|stream| Box::pin(stream) as Io)
                    .map_err(|_| VelaError::Transport)
            }
            _ => Err(VelaError::Unavailable(
                "IPC transport is unavailable on this platform".into(),
            )),
        }
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, VelaError> {
        tokio::time::timeout(
            Duration::from_secs(15),
            self.request_inner(method, path, body),
        )
        .await
        .map_err(|_| VelaError::Transport)?
    }

    async fn request_inner(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, VelaError> {
        let (status, bytes) = if let ControllerEndpoint::Http(base) = &self.endpoint {
            let url = base
                .join(path)
                .map_err(|_| VelaError::Configuration("invalid API path".into()))?;
            let mut request = self.http.request(method, url);
            if let Some(auth) = &self.authorization {
                request = request.header(AUTHORIZATION, auth);
            }
            if let Some(body) = body {
                request = request.json(&body);
            }
            let mut response = request.send().await.map_err(|_| VelaError::Transport)?;
            let status = response.status();
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| VelaError::Transport)? {
                if bytes.len() + chunk.len() > MAX_BODY {
                    return Err(VelaError::Response);
                }
                bytes.extend_from_slice(&chunk);
            }
            (status, bytes)
        } else {
            let io = self.ipc().await?;
            let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(io))
                .await
                .map_err(|_| VelaError::Transport)?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            let mut request = Request::builder()
                .method(method)
                .uri(path)
                .header("Host", "localhost")
                .header("Content-Type", "application/json");
            if let Some(auth) = &self.authorization {
                request = request.header(AUTHORIZATION, auth);
            }
            let data = body
                .map(|b| serde_json::to_vec(&b))
                .transpose()
                .map_err(|_| VelaError::Response)?
                .unwrap_or_default();
            let request = request
                .body(Full::new(Bytes::from(data)))
                .map_err(|_| VelaError::Response)?;
            let response = sender
                .send_request(request)
                .await
                .map_err(|_| VelaError::Transport)?;
            let status = response.status();
            let bytes = Limited::new(response.into_body(), MAX_BODY)
                .collect()
                .await
                .map_err(|_| VelaError::Response)?
                .to_bytes()
                .to_vec();
            (status, bytes)
        };
        if !status.is_success() {
            return Err(VelaError::Controller {
                status: status.as_u16(),
            });
        }
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes).map_err(|_| VelaError::Response)
    }

    pub async fn version(&self) -> Result<String, VelaError> {
        self.request(Method::GET, "/version", None).await?["version"]
            .as_str()
            .map(String::from)
            .ok_or(VelaError::Response)
    }

    pub async fn configs(&self) -> Result<Value, VelaError> {
        self.request(Method::GET, "/configs", None).await
    }
    pub async fn set_mode(&self, mode: OutboundMode) -> Result<(), VelaError> {
        self.request(Method::PATCH, "/configs", Some(json!({"mode": mode})))
            .await
            .map(|_| ())
    }
    pub async fn set_mixed_port(&self, port: u16) -> Result<(), VelaError> {
        self.request(Method::PATCH, "/configs", Some(json!({"mixed-port": port})))
            .await
            .map(|_| ())
    }
    pub async fn set_tun(&self, enabled: bool) -> Result<(), VelaError> {
        self.request(
            Method::PATCH,
            "/configs",
            Some(json!({"tun": {"enable": enabled}})),
        )
        .await
        .map(|_| ())
    }
    pub async fn reload(&self, payload: &str) -> Result<(), VelaError> {
        self.request(
            Method::PUT,
            "/configs?force=true",
            Some(json!({"payload": payload})),
        )
        .await
        .map(|_| ())
    }
    pub async fn reload_path(&self, path: &str) -> Result<(), VelaError> {
        self.request(
            Method::PUT,
            "/configs?force=true",
            Some(json!({"path": path})),
        )
        .await
        .map(|_| ())
    }
    pub async fn select_proxy(&self, group: &str, node: &str) -> Result<(), VelaError> {
        self.request(
            Method::PUT,
            &format!("/proxies/{}", segment(group)),
            Some(json!({"name": node})),
        )
        .await
        .map(|_| ())
    }
    pub async fn delay(&self, name: &str) -> Result<u32, VelaError> {
        self.delay_url(name, "https://www.gstatic.com/generate_204")
            .await
    }
    pub async fn delay_url(&self, name: &str, url: &str) -> Result<u32, VelaError> {
        let encoded_url = segment(url);
        let path = format!(
            "/proxies/{}/delay?timeout=5000&url={encoded_url}",
            segment(name)
        );
        self.request(Method::GET, &path, None).await?["delay"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(VelaError::Response)
    }
    pub async fn disconnect(&self, id: Option<&str>) -> Result<(), VelaError> {
        let path = id.map_or("/connections".into(), |id| {
            format!("/connections/{}", segment(id))
        });
        self.request(Method::DELETE, &path, None).await.map(|_| ())
    }
    pub async fn proxies(&self) -> Result<ProxySnapshot, VelaError> {
        #[derive(Deserialize)]
        struct Response {
            proxies: HashMap<String, ProxyDto>,
        }
        let data = self.request(Method::GET, "/proxies", None).await?;
        let response: Response = serde_json::from_value(data).map_err(|_| VelaError::Response)?;
        let mut groups = Vec::new();
        for (name, p) in &response.proxies {
            if p.all.is_empty() {
                continue;
            }
            groups.push(ProxyGroup {
                name: name.clone(),
                kind: p.kind.clone(),
                selected: p.now.clone(),
                nodes: p
                    .all
                    .iter()
                    .map(|name| {
                        let proxy = response.proxies.get(name);
                        ProxyNode {
                            name: name.clone(),
                            protocol: proxy.map_or(String::new(), |p| p.kind.clone()),
                            delay_ms: proxy
                                .and_then(|p| p.history.last())
                                .map(|h| h.delay)
                                .filter(|d| *d > 0),
                            dialer_proxy: proxy
                                .and_then(|p| p.dialer_proxy.as_deref())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned),
                        }
                    })
                    .collect(),
            });
        }
        groups.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(ProxySnapshot { groups })
    }
    pub async fn rules(&self) -> Result<RuleSnapshot, VelaError> {
        let value = self.request(Method::GET, "/rules", None).await?;
        let rules = value["rules"]
            .as_array()
            .ok_or(VelaError::Response)?
            .iter()
            .map(|r| Rule {
                kind: r["type"].as_str().unwrap_or_default().into(),
                payload: r["payload"].as_str().unwrap_or_default().into(),
                policy: r["proxy"].as_str().unwrap_or_default().into(),
                disabled: r["extra"]["disabled"].as_bool().unwrap_or_default(),
            })
            .collect();
        Ok(RuleSnapshot {
            rules,
            imported_count: 0,
        })
    }

    pub async fn providers(&self, kind: ProviderKind) -> Result<Vec<Provider>, VelaError> {
        let value = self.request(Method::GET, provider_path(kind), None).await?;
        let mut items: Vec<_> = value["providers"]
            .as_object()
            .ok_or(VelaError::Response)?
            .iter()
            .filter_map(|(name, value)| {
                let source_kind = value["vehicleType"].as_str().unwrap_or_default();
                if kind == ProviderKind::Proxies && source_kind.eq_ignore_ascii_case("compatible") {
                    return None;
                }
                let usage = &value["subscriptionInfo"];
                let field = |key: &str, legacy: &str| {
                    usage[key].as_u64().or_else(|| usage[legacy].as_u64())
                };
                let updated = value["updatedAt"]
                    .as_str()
                    .and_then(|stamp| stamp.parse::<jiff::Timestamp>().ok())
                    .filter(|stamp| stamp.as_second() > 0)
                    .map(|stamp| {
                        stamp
                            .to_zoned(jiff::tz::TimeZone::system())
                            .strftime("%Y-%m-%d %H:%M")
                            .to_string()
                    });
                Some(Provider {
                    name: name.clone(),
                    source_kind: source_kind.into(),
                    behavior: value["behavior"].as_str().unwrap_or_default().into(),
                    format: value["format"].as_str().unwrap_or_default().into(),
                    count: match kind {
                        ProviderKind::Rules => value["ruleCount"].as_u64().unwrap_or_default(),
                        ProviderKind::Proxies => value["proxies"]
                            .as_array()
                            .map_or(0, |nodes| nodes.len() as u64),
                    },
                    updated,
                    usage: usage.as_object().map(|_| SubscriptionUsage {
                        upload: field("Upload", "upload").unwrap_or_default(),
                        download: field("Download", "download").unwrap_or_default(),
                        total: field("Total", "total").filter(|&total| total > 0),
                        expires_at: field("Expire", "expire").filter(|&expire| expire > 0),
                    }),
                    inline_rules: (kind == ProviderKind::Rules
                        && source_kind.eq_ignore_ascii_case("inline"))
                    .then(|| {
                        value["payload"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|item| item.as_str().map(str::to_owned))
                            .collect()
                    }),
                })
            })
            .collect();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(items)
    }

    pub async fn refresh_provider(&self, kind: ProviderKind, name: &str) -> Result<(), VelaError> {
        let path = format!("{}/{}", provider_path(kind), segment(name));
        self.request(Method::PUT, &path, None).await.map(|_| ())
    }

    pub async fn stream(
        &self,
        kind: StreamKind,
    ) -> Result<BoxStream<'static, Result<Message, tokio_tungstenite::tungstenite::Error>>, VelaError>
    {
        let path = kind.path();
        let url = match &self.endpoint {
            ControllerEndpoint::Http(base) => {
                let mut url = base.join(path).map_err(|_| VelaError::Response)?;
                let scheme = if base.scheme() == "https" {
                    "wss"
                } else {
                    "ws"
                };
                url.set_scheme(scheme).map_err(|_| VelaError::Response)?;
                url.to_string()
            }
            _ => format!("ws://localhost{path}"),
        };
        let mut request = url.into_client_request().map_err(|_| VelaError::Response)?;
        if let Some(auth) = &self.authorization {
            request.headers_mut().insert(AUTHORIZATION, auth.clone());
        }
        let config = Some(
            WebSocketConfig::default()
                .max_message_size(Some(MAX_BODY))
                .max_frame_size(Some(MAX_BODY)),
        );
        tokio::time::timeout(Duration::from_secs(8), async {
            if matches!(self.endpoint, ControllerEndpoint::Http(_)) {
                let (socket, _) = connect_async_with_config(request, config, false)
                    .await
                    .map_err(|_| VelaError::Transport)?;
                Ok(socket.boxed())
            } else {
                let (socket, _) = client_async_with_config(request, self.ipc().await?, config)
                    .await
                    .map_err(|_| VelaError::Transport)?;
                Ok(socket.boxed())
            }
        })
        .await
        .map_err(|_| VelaError::Transport)?
    }
}

fn segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[derive(Deserialize)]
struct ProxyDto {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    all: Vec<String>,
    #[serde(default)]
    now: String,
    #[serde(default)]
    history: Vec<Delay>,
    #[serde(default, rename = "dialer-proxy", alias = "dialerProxy")]
    dialer_proxy: Option<String>,
}
#[derive(Deserialize)]
struct Delay {
    delay: u32,
}

#[derive(Clone, Copy, Debug)]
pub enum StreamKind {
    Traffic,
    Memory,
    Connections,
    Logs,
}
impl StreamKind {
    pub const ALL: [Self; 4] = [Self::Traffic, Self::Memory, Self::Connections, Self::Logs];
    pub fn path(self) -> &'static str {
        match self {
            Self::Traffic => "/traffic",
            Self::Memory => "/memory",
            Self::Connections => "/connections?interval=1000",
            Self::Logs => "/logs?level=info",
        }
    }
}

fn provider_path(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Rules => "/providers/rules",
        ProviderKind::Proxies => "/providers/proxies",
    }
}

pub(crate) fn connection_start(timestamp: jiff::Timestamp) -> ConnectionStart {
    static LOCAL_TIME: LazyLock<jiff::tz::TimeZone> = LazyLock::new(jiff::tz::TimeZone::system);
    ConnectionStart {
        unix_ms: timestamp.as_millisecond(),
        local_time: timestamp
            .to_zoned(LOCAL_TIME.clone())
            .strftime("%H:%M:%S")
            .to_string(),
    }
}

fn connection_port(value: &Value) -> u16 {
    value
        .as_str()
        .and_then(|s| s.parse().ok())
        .or_else(|| value.as_u64().and_then(|value| u16::try_from(value).ok()))
        .unwrap_or_default()
}

pub fn decode_connections(value: &Value) -> Result<Vec<Connection>, VelaError> {
    let Some(entries) = value.get("connections") else {
        return Err(VelaError::Response);
    };
    if entries.is_null() {
        return Ok(Vec::new());
    }
    entries
        .as_array()
        .ok_or(VelaError::Response)?
        .iter()
        .map(|entry| {
            let id = entry["id"].as_str().ok_or(VelaError::Response)?.to_owned();
            let m = &entry["metadata"];
            let host = m["host"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| m["sniffHost"].as_str().filter(|s| !s.is_empty()))
                .or_else(|| m["destinationIP"].as_str())
                .unwrap_or_default()
                .to_owned();
            let process_path = m["processPath"].as_str().unwrap_or_default().to_owned();
            let process = m["process"]
                .as_str()
                .filter(|process| !process.is_empty())
                .or_else(|| process_path.rsplit(['/', '\\']).next())
                .unwrap_or_default()
                .to_owned();
            let chains: Vec<_> = entry["chains"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .rev()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let rule = entry["rule"].as_str().unwrap_or_default().to_owned();
            let rule_payload = entry["rulePayload"].as_str().unwrap_or_default().to_owned();
            let source = m["sourceIP"]
                .as_str()
                .and_then(|ip| ip.parse().ok())
                .map(|ip| SocketAddr::new(ip, connection_port(&m["sourcePort"])));
            let started = entry["start"]
                .as_str()
                .and_then(|value| value.parse().ok())
                .map(connection_start);
            let mut connection = Connection {
                id,
                host,
                process,
                process_path,
                rule,
                rule_payload,
                chains,
                port: connection_port(&m["destinationPort"]),
                source,
                destination_ip: m["destinationIP"].as_str().and_then(|ip| ip.parse().ok()),
                inbound: m["type"].as_str().unwrap_or_default().into(),
                remote: m["remoteDestination"].as_str().unwrap_or_default().into(),
                started,
                ended_at_ms: None,
                network: m["network"].as_str().unwrap_or_default().into(),
                upload: entry["upload"].as_u64().unwrap_or_default(),
                download: entry["download"].as_u64().unwrap_or_default(),
                search_index: Default::default(),
            };
            connection.search_index = (&connection).into();
            Ok(connection)
        })
        .collect()
}

#[cfg(test)]
mod connection_tests {
    use super::*;

    #[test]
    fn decodes_mihomo_timing_and_socket_fields() -> Result<(), VelaError> {
        let response = json!({"connections": [{
            "id": "fixture",
            "start": "2026-01-01T01:00:00.125+08:00",
            "metadata": {
                "host": "fixture.test", "process": "", "processPath": "/Applications/VelaFixture",
                "sourceIP": "::1", "sourcePort": "48882", "destinationIP": "192.0.2.42",
                "destinationPort": 443, "type": "SOCKS5", "network": "tcp",
                "remoteDestination": "198.51.100.9:8443"
            },
            "chains": ["JP-01", "Development"]
        }]});
        let connections = decode_connections(&response)?;
        let connection = connections.first().ok_or(VelaError::Response)?;
        let time = "2025-12-31T17:00:00.125Z"
            .parse::<jiff::Timestamp>()
            .map_err(|_| VelaError::Response)?;
        assert_eq!(
            connection.started.as_ref().map(|time| time.unix_ms),
            Some(time.as_millisecond())
        );
        assert_eq!(
            connection.source.map(|addr| addr.to_string()).as_deref(),
            Some("[::1]:48882")
        );
        assert_eq!(
            connection
                .destination_ip
                .map(|addr| addr.to_string())
                .as_deref(),
            Some("192.0.2.42")
        );
        assert_eq!(connection.process, "VelaFixture");
        assert_eq!(connection.remote, "198.51.100.9:8443");
        assert_eq!(connection.chains, ["Development", "JP-01"]);
        Ok(())
    }
}
