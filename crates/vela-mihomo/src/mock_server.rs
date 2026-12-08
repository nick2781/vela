//! A protocol fixture with authentication, mutable REST state and all four WS feeds.
use crate::{ControllerEndpoint, MockSource};
use axum::{
    Json, Router,
    extract::{
        Path, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{RwLock, watch};
use vela_domain::VelaError;

#[derive(Clone)]
struct ServerState {
    secret: Arc<String>,
    config: Arc<RwLock<Value>>,
    selected: Arc<RwLock<String>>,
    alive: watch::Receiver<bool>,
}

pub struct MockMihomoServer {
    pub endpoint: ControllerEndpoint,
    shutdown: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl MockMihomoServer {
    pub async fn tcp(secret: &str) -> Result<Self, VelaError> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| VelaError::Transport)?;
        let address = listener.local_addr().map_err(|_| VelaError::Transport)?;
        let endpoint = ControllerEndpoint::parse(&format!("http://{address}"))?;
        let (shutdown, alive) = watch::channel(true);
        let router = router(secret, alive.clone());
        let task = tokio::spawn(async move {
            let mut alive = alive;
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = alive.changed().await;
                })
                .await;
        });
        Ok(Self {
            endpoint,
            shutdown,
            task,
        })
    }

    #[cfg(unix)]
    pub async fn unix(path: &std::path::Path, secret: &str) -> Result<Self, VelaError> {
        let listener = tokio::net::UnixListener::bind(path).map_err(|_| VelaError::Transport)?;
        let endpoint = ControllerEndpoint::Unix(path.into());
        let (shutdown, alive) = watch::channel(true);
        let router = router(secret, alive.clone());
        let task = tokio::spawn(async move {
            let mut alive = alive;
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = alive.changed().await;
                })
                .await;
        });
        Ok(Self {
            endpoint,
            shutdown,
            task,
        })
    }
}
impl Drop for MockMihomoServer {
    fn drop(&mut self) {
        let _ = self.shutdown.send(false);
        self.task.abort();
    }
}

fn router(secret: &str, alive: watch::Receiver<bool>) -> Router {
    let state = ServerState {
        secret: Arc::new(secret.into()),
        alive,
        selected: Arc::new(RwLock::new("HK-01".into())),
        config: Arc::new(RwLock::new(
            json!({"mode":"rule", "mixed-port":7890, "tun":{"enable":false}}),
        )),
    };
    Router::new()
        .route(
            "/version",
            get(|| async { Json(json!({"version":"mock-1.0", "meta":true})) }),
        )
        .route(
            "/configs",
            get(|State(s): State<ServerState>| async move { Json(s.config.read().await.clone()) })
                .patch(
                    |State(s): State<ServerState>, Json(body): Json<Value>| async move {
                        if let (Some(target), Some(source)) =
                            (s.config.write().await.as_object_mut(), body.as_object())
                        {
                            for (key, value) in source {
                                target.insert(key.clone(), value.clone());
                            }
                        }
                        StatusCode::NO_CONTENT
                    },
                )
                .put(|Json(body): Json<Value>| async move {
                    if body["payload"].is_string() {
                        StatusCode::NO_CONTENT
                    } else {
                        StatusCode::BAD_REQUEST
                    }
                }),
        )
        .route("/proxies", get(proxies))
        .route(
            "/proxies/{name}",
            axum::routing::put(
                |State(s): State<ServerState>,
                 Path(name): Path<String>,
                 Json(body): Json<Value>| async move {
                    if name != "Proxy" {
                        return StatusCode::NOT_FOUND;
                    }
                    let Some(node) = body["name"]
                        .as_str()
                        .filter(|n| ["HK-01", "JP-01", "SG-01", "US-01"].contains(n))
                    else {
                        return StatusCode::BAD_REQUEST;
                    };
                    *s.selected.write().await = node.into();
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .route(
            "/proxies/{name}/delay",
            get(|Path(_): Path<String>| async { Json(json!({"delay":42})) }),
        )
        .route(
            "/rules",
            get(|| async {
                Json(json!({"rules":[{"type":"Match", "payload":"", "proxy":"Proxy"}]}))
            }),
        )
        .route(
            "/connections",
            get(connection_feed).delete(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/connections/{id}",
            axum::routing::delete(|| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/traffic",
            get(|State(s): State<ServerState>, ws: WebSocketUpgrade| async {
                ws.on_upgrade(move |socket| feed(socket, s, "traffic"))
            }),
        )
        .route(
            "/memory",
            get(|State(s): State<ServerState>, ws: WebSocketUpgrade| async {
                ws.on_upgrade(move |socket| feed(socket, s, "memory"))
            }),
        )
        .route(
            "/logs",
            get(|State(s): State<ServerState>, ws: WebSocketUpgrade| async {
                ws.on_upgrade(move |socket| feed(socket, s, "logs"))
            }),
        )
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

async fn authenticate(
    State(s): State<ServerState>,
    headers: HeaderMap,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    if !s.secret.is_empty()
        && headers.get("Authorization").and_then(|h| h.to_str().ok())
            != Some(format!("Bearer {}", s.secret).as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

async fn proxies(State(s): State<ServerState>) -> Json<Value> {
    let mut map = serde_json::Map::new();
    let source = MockSource::proxies();
    let g = &source.groups[0];
    map.insert("Proxy".into(), json!({"type":"Selector", "now":*s.selected.read().await, "all":g.nodes.iter().map(|n| &n.name).collect::<Vec<_>>()}));
    for node in &g.nodes {
        map.insert(
            node.name.clone(),
            json!({"type":node.protocol, "history":[{"delay":node.delay_ms.unwrap_or_default()}]}),
        );
    }
    Json(json!({"proxies":map}))
}

async fn connection_feed(
    State(s): State<ServerState>,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    match ws {
        Ok(ws) => ws.on_upgrade(move |socket| feed(socket, s, "connections")),
        Err(_) => Json(connections(1)).into_response(),
    }
}

fn connections(tick: u64) -> Value {
    json!({"downloadTotal":tick * 4096, "uploadTotal":tick * 1024, "connections":[{
        "id":"fixture-1", "metadata":{"host":"example.com", "destinationPort":"443", "network":"tcp", "process":"Mock Browser"},
        "download":tick * 4096, "upload":tick * 1024, "rule":"Match", "chains":["HK-01", "Proxy"]
    }]})
}

async fn feed(mut socket: WebSocket, mut state: ServerState, kind: &str) {
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    let mut tick = 0_u64;
    loop {
        tokio::select! {
            _ = state.alive.changed() => break,
            _ = interval.tick() => {
                tick += 1;
                let value = match kind {
                    "traffic" => json!({"up":1024, "down":4096, "upTotal":tick * 1024, "downTotal":tick * 4096}),
                    "memory" => json!({"inuse":50_331_648}),
                    "logs" => json!({"type":"info", "payload":"mock controller sample"}),
                    _ => connections(tick),
                };
                if socket.send(Message::Text(value.to_string().into())).await.is_err() { break; }
            }
            message = socket.recv() => {
                if matches!(message, None | Some(Err(_)) | Some(Ok(Message::Close(_)))) { break; }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MihomoClient, StreamKind, decode_connections};
    use futures_util::StreamExt;
    use vela_domain::OutboundMode;

    async fn exercise(server: MockMihomoServer) -> Result<(), VelaError> {
        let client = MihomoClient::new(server.endpoint.clone(), Some("test-secret"))?;
        assert_eq!(client.version().await?, "mock-1.0");
        client.set_mode(OutboundMode::Global).await?;
        assert_eq!(client.configs().await?["mode"], "global");
        client.select_proxy("Proxy", "JP-01").await?;
        assert_eq!(client.proxies().await?.groups[0].selected, "JP-01");
        assert_eq!(client.delay("HK-01").await?, 42);
        assert_eq!(client.rules().await?.rules.len(), 1);
        client.reload("rules: [MATCH,DIRECT]").await?;
        client.disconnect(None).await?;
        for kind in StreamKind::ALL {
            let mut stream = client.stream(kind).await?;
            let message = tokio::time::timeout(Duration::from_secs(2), stream.next())
                .await
                .map_err(|_| VelaError::Transport)?
                .ok_or(VelaError::Transport)?
                .map_err(|_| VelaError::Transport)?;
            let value: Value =
                serde_json::from_str(message.to_text().map_err(|_| VelaError::Response)?)
                    .map_err(|_| VelaError::Response)?;
            if matches!(kind, StreamKind::Connections) {
                let connections = decode_connections(&value)?;
                assert_eq!(connections[0].host, "example.com");
                assert_eq!(connections[0].chains, ["Proxy", "HK-01"]);
            }
        }
        let unauthorized = MihomoClient::new(server.endpoint.clone(), Some("wrong"))?;
        assert!(matches!(
            unauthorized.version().await,
            Err(VelaError::Controller { status: 401 })
        ));
        assert!(unauthorized.stream(StreamKind::Traffic).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn tcp_rest_ws_and_authentication() -> Result<(), VelaError> {
        exercise(MockMihomoServer::tcp("test-secret").await?).await
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn uds_rest_ws_and_authentication() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        // macOS Unix socket paths have a 104-byte limit; /tmp is short enough.
        let path = dir.path().join("mihomo.sock");
        exercise(MockMihomoServer::unix(&path, "test-secret").await?).await?;
        Ok(())
    }
}
