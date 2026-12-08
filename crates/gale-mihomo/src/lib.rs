//! Mihomo transports and deterministic offline source.
mod client;
mod dns;
pub mod mock_server;
pub use client::*;
pub use dns::query_name;
use gale_domain::{Connection, ProxyGroup, ProxyNode, ProxySnapshot, TrafficSample};

#[derive(Default)]
pub struct MockSource {
    tick: u64,
}

impl MockSource {
    pub fn sample(&mut self) -> (TrafficSample, Vec<Connection>) {
        self.tick += 1;
        let wave = (self.tick % 24) as f64 / 24.0 * std::f64::consts::TAU;
        let traffic = TrafficSample {
            upload: 40_000 + (wave.sin().abs() * 180_000.0) as u64,
            download: 400_000 + (wave.cos().abs() * 2_000_000.0) as u64,
        };
        let activity = [
            ("github.com", "Safari", "Development", "HK-01"),
            ("docs.rs", "Safari", "Development", "HK-01"),
            ("crates.io", "cargo", "Development", "HK-01"),
            ("www.rust-lang.org", "Safari", "DIRECT", ""),
        ];
        let connections = activity
            .iter()
            .enumerate()
            .map(|(i, &(host, process, policy, outbound))| {
                let chains = [policy, outbound]
                    .into_iter()
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect();
                let mut connection = Connection {
                    id: format!("mock-{i}"),
                    host: host.into(),
                    port: 443,
                    network: "TCP".into(),
                    process: process.into(),
                    rule: "DomainSuffix".into(),
                    rule_payload: host.into(),
                    chains,
                    upload: self.tick * 1024 * (i as u64 + 1),
                    download: self.tick * 16_384 * (i as u64 + 1),
                    search_index: Default::default(),
                };
                connection.search_index = (&connection).into();
                connection
            })
            .collect();
        (traffic, connections)
    }

    pub fn proxies() -> ProxySnapshot {
        ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: "HK-01".into(),
                nodes: [("HK-01", 42), ("JP-01", 86), ("SG-01", 165), ("US-01", 246)]
                    .into_iter()
                    .map(|(name, delay)| ProxyNode {
                        name: name.into(),
                        protocol: "Shadowsocks".into(),
                        delay_ms: Some(delay),
                    })
                    .collect(),
            }],
        }
    }
}
