//! Concord/Clash controller transports and deterministic offline source.
mod client;
mod dns;
pub mod mock_server;
pub use client::*;
pub use dns::query_name;
use vela_domain::{Connection, ProxyGroup, ProxyNode, ProxySnapshot, TrafficSample};

#[derive(Default)]
pub struct MockSource {
    tick: u64,
    epoch_ms: i64,
}

impl MockSource {
    pub fn sample(&mut self) -> (TrafficSample, Vec<Connection>) {
        self.tick += 1;
        if self.tick == 1 {
            self.epoch_ms = jiff::Timestamp::now().as_millisecond();
        }
        let wave = (self.tick % 24) as f64 / 24.0 * std::f64::consts::TAU;
        let traffic = TrafficSample {
            upload: 40_000 + (wave.sin().abs() * 180_000.0) as u64,
            download: 400_000 + (wave.cos().abs() * 2_000_000.0) as u64,
        };
        let activity: &[(&str, &str, &[&str])] = &[
            ("github.com", "Safari", &["Development", "HK-01"]),
            ("docs.rs", "Safari", &["Development", "HK-01"]),
            ("crates.io", "cargo", &["Development", "HK-01"]),
            ("www.rust-lang.org", "Safari", &["DIRECT"]),
            ("cdn.example.test", "Firefox", &["AI", "JP-01", "SG-01"]),
            ("assets.example.test", "Firefox", &["AI", "JP-01", "SG-01"]),
            ("api.example.test", "curl", &["DIRECT"]),
            ("registry.example.test", "cargo", &["Development", "HK-01"]),
            ("sync.example.test", "Calendar", &["DIRECT"]),
            ("mail.example.test", "Mail", &["DIRECT"]),
            ("updates.example.test", "Software Update", &["DIRECT"]),
            ("status.example.test", "curl", &["DIRECT"]),
            ("metrics.example.test", "Monitor", &["Telemetry", "DE-01"]),
            ("editor.example.test", "Code", &["Development", "HK-01"]),
            ("chat.example.test", "Safari", &["AI", "JP-01", "SG-01"]),
            ("dns.example.test", "System", &["DIRECT"]),
        ];
        let connections = activity
            .iter()
            .enumerate()
            .map(|(i, &(host, process, chain_slice))| {
                let chains = chain_slice.iter().map(|s| (*s).to_owned()).collect();
                let rotating = i >= 12;
                let generation = if rotating {
                    self.tick.saturating_sub(1) / 4
                } else {
                    0
                };
                let id = if rotating {
                    format!("demo-{i}-{generation}")
                } else {
                    format!("mock-{i}")
                };
                let seconds = (generation as i64).saturating_mul(4) - (i as i64 * 7) - 1;
                let started = jiff::Timestamp::from_millisecond(
                    self.epoch_ms.saturating_add(seconds.saturating_mul(1000)),
                )
                .ok()
                .map(client::connection_start);
                let (port, network, inbound) = match i {
                    1 | 10 => (80, "TCP", "HTTP"),
                    4 | 13 => (5223, "TCP", "Tun"),
                    8 => (443, "UDP", "Tun"),
                    12 => (53, "UDP", "Tun"),
                    15 => (3478, "UDP", "Tun"),
                    _ => (443, "TCP", "HTTPS"),
                };
                let mut connection = Connection {
                    id,
                    host: host.into(),
                    port,
                    network: network.into(),
                    inbound: inbound.into(),
                    process: process.into(),
                    rule: "DomainSuffix".into(),
                    rule_payload: host.into(),
                    chains,
                    started,
                    source: Some(std::net::SocketAddr::from((
                        [127, 0, 0, 1],
                        49_200 + i as u16,
                    ))),
                    destination_ip: Some(std::net::IpAddr::from([192, 0, 2, (i + 10) as u8])),
                    upload: self.tick * 1024 * (i as u64 + 1),
                    download: self.tick * 16_384 * (i as u64 + 1),
                    ..Default::default()
                };
                connection.search_index = (&connection).into();
                connection
            })
            .collect();
        (traffic, connections)
    }

    pub fn proxies() -> ProxySnapshot {
        let nodes = |items: &[(&str, &str, Option<u32>, Option<&str>)]| {
            items
                .iter()
                .map(|&(name, protocol, delay_ms, dialer)| ProxyNode {
                    name: name.into(),
                    protocol: protocol.into(),
                    delay_ms,
                    dialer_proxy: dialer.map(str::to_owned),
                })
                .collect()
        };
        ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: "HK-01".into(),
                    nodes: nodes(&[
                        ("HK-01", "Shadowsocks", Some(42), None),
                        ("JP-01", "VLESS", Some(86), None),
                        ("SG-01", "Trojan", Some(165), Some("JP-01")),
                        ("DE-01", "VLESS", Some(188), None),
                        ("US-01", "Hysteria2", Some(246), None),
                    ]),
                },
                ProxyGroup {
                    name: "Development".into(),
                    kind: "Selector".into(),
                    selected: "Proxy".into(),
                    nodes: nodes(&[
                        ("Proxy", "Selector", None, None),
                        ("JP-01", "VLESS", Some(86), None),
                        ("DIRECT", "Direct", None, None),
                    ]),
                },
                ProxyGroup {
                    name: "AI".into(),
                    kind: "Relay".into(),
                    selected: "SG-01".into(),
                    nodes: nodes(&[
                        ("JP-01", "VLESS", Some(86), None),
                        ("SG-01", "Trojan", Some(165), Some("JP-01")),
                    ]),
                },
                ProxyGroup {
                    name: "Telemetry".into(),
                    kind: "Fallback".into(),
                    selected: "DE-01".into(),
                    nodes: nodes(&[
                        ("DE-01", "VLESS", Some(188), None),
                        ("SG-01", "Trojan", Some(165), None),
                        ("DIRECT", "Direct", None, None),
                        ("REJECT", "Reject", None, None),
                    ]),
                },
            ],
        }
    }
}
