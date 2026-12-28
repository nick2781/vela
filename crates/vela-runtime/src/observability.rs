use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;
use vela_domain::{
    ConnectionSnapshot, DNS_STREAM_CAPACITY, DailyTrafficEntry, DnsQueryEvent, DnsStreamSnapshot,
    HISTORY_DAYS_CAPACITY, NodeStability, StabilitySnapshot, TrafficHistorySnapshot, TrafficRank,
};

pub(super) struct DnsStreamTracker {
    events: VecDeque<DnsQueryEvent>,
    next_id: u64,
    tx: watch::Sender<Arc<DnsStreamSnapshot>>,
}

impl DnsStreamTracker {
    pub(super) fn new(tx: watch::Sender<Arc<DnsStreamSnapshot>>) -> Self {
        Self {
            events: VecDeque::new(),
            next_id: 0,
            tx,
        }
    }

    pub(super) fn record(
        &mut self,
        domain: String,
        record_type: String,
        answer: String,
        upstream: String,
        elapsed_ms: Option<u64>,
        cached: bool,
    ) {
        self.next_id += 1;
        let event = DnsQueryEvent {
            id: self.next_id,
            timestamp: local_hms(),
            domain,
            record_type,
            answer,
            upstream,
            elapsed_ms,
            cached,
        };
        self.events.push_front(event);
        while self.events.len() > DNS_STREAM_CAPACITY {
            self.events.pop_back();
        }
        self.tx.send_replace(Arc::new(DnsStreamSnapshot {
            events: self.events.iter().cloned().collect(),
        }));
    }

    pub(super) fn ingest_log_line(&mut self, message: &str) {
        if let Some(parsed) = parse_dns_log_line(message) {
            self.record(
                parsed.domain,
                parsed.record_type,
                parsed.answer,
                parsed.upstream,
                parsed.elapsed_ms,
                parsed.cached,
            );
        }
    }

    pub(super) fn clear(&mut self) {
        self.events.clear();
        self.tx
            .send_replace(Arc::new(DnsStreamSnapshot { events: Vec::new() }));
    }
}

struct ParsedDnsLine {
    domain: String,
    record_type: String,
    answer: String,
    upstream: String,
    elapsed_ms: Option<u64>,
    cached: bool,
}

fn parse_dns_log_line(message: &str) -> Option<ParsedDnsLine> {
    let lower = message.to_ascii_lowercase();
    if !(lower.contains("[dns]") || lower.contains("fake-ip") || lower.contains("resolve")) {
        return None;
    }
    // Common Mihomo formats:
    // "[DNS] api.github.com --> 140.82.114.6 (18ms)"
    // "[DNS] resolve example.com A -> 93.184.216.34"
    let arrow = if message.contains("-->") {
        "-->"
    } else if message.contains("->") {
        "->"
    } else {
        return None;
    };
    let (left, right) = message.split_once(arrow)?;
    let domain = left
        .split_whitespace()
        .rev()
        .find(|tok| tok.contains('.') && !tok.starts_with('['))?
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '_')
        .to_owned();
    if domain.is_empty() {
        return None;
    }
    let record_type = if lower.contains(" aaaa") {
        "AAAA"
    } else if lower.contains(" cname") {
        "CNAME"
    } else if lower.contains(" https") {
        "HTTPS"
    } else {
        "A"
    }
    .to_owned();
    let answer = right
        .split_whitespace()
        .next()
        .unwrap_or("—")
        .trim_matches([',', ';', '[', ']'])
        .to_owned();
    let cached = lower.contains("cache");
    let upstream = if lower.contains("fake-ip") || answer.starts_with("198.18.") {
        "FakeIP".into()
    } else if cached {
        "Cache".into()
    } else {
        "Concord DNS".into()
    };
    let elapsed_ms = right
        .split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|tok| tok.strip_suffix("ms")?.parse::<u64>().ok());
    Some(ParsedDnsLine {
        domain,
        record_type,
        answer,
        upstream,
        elapsed_ms,
        cached,
    })
}

pub(super) struct StabilityTracker {
    nodes: HashMap<String, NodeStability>,
    tx: watch::Sender<Arc<StabilitySnapshot>>,
}

impl StabilityTracker {
    pub(super) fn new(tx: watch::Sender<Arc<StabilitySnapshot>>) -> Self {
        Self {
            nodes: HashMap::new(),
            tx,
        }
    }

    pub(super) fn record(&mut self, name: &str, delay_ms: Option<u32>) {
        let entry = self
            .nodes
            .entry(name.to_owned())
            .or_insert_with(|| NodeStability {
                name: name.to_owned(),
                ..Default::default()
            });
        entry.record(delay_ms);
        self.publish();
    }

    fn publish(&self) {
        let mut nodes: Vec<NodeStability> = self.nodes.values().cloned().collect();
        nodes.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        self.tx.send_replace(Arc::new(StabilitySnapshot { nodes }));
    }
}

pub(super) struct TrafficHistoryTracker {
    path: PathBuf,
    snapshot: TrafficHistorySnapshot,
    last_upload_total: u64,
    last_download_total: u64,
    last_saved: Instant,
    dirty: bool,
    tx: watch::Sender<Arc<TrafficHistorySnapshot>>,
}

impl TrafficHistoryTracker {
    pub(super) fn load(data_dir: &Path, tx: watch::Sender<Arc<TrafficHistorySnapshot>>) -> Self {
        let path = data_dir.join("traffic-history.json");
        let snapshot: TrafficHistorySnapshot = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        tx.send_replace(Arc::new(snapshot.clone()));
        Self {
            path,
            snapshot,
            last_upload_total: 0,
            last_download_total: 0,
            last_saved: Instant::now(),
            dirty: false,
            tx,
        }
    }

    pub(super) fn ingest(
        &mut self,
        upload_total: u64,
        download_total: u64,
        connections: &ConnectionSnapshot,
    ) {
        let delta_up = upload_total.saturating_sub(self.last_upload_total);
        let delta_down = download_total.saturating_sub(self.last_download_total);
        self.last_upload_total = upload_total;
        self.last_download_total = download_total;
        if delta_up == 0 && delta_down == 0 {
            return;
        }
        let today = utc_today();
        let entry = if let Some(first) = self.snapshot.days.first_mut()
            && first.date == today
        {
            first
        } else {
            self.snapshot.days.insert(
                0,
                DailyTrafficEntry {
                    date: today,
                    ..Default::default()
                },
            );
            self.snapshot.days.truncate(HISTORY_DAYS_CAPACITY);
            &mut self.snapshot.days[0]
        };
        entry.upload = entry.upload.saturating_add(delta_up);
        entry.download = entry.download.saturating_add(delta_down);
        entry.connections = entry.connections.max(connections.active.len() as u64);
        if !connections.by_process.is_empty() {
            entry.top_processes = connections.by_process.iter().take(12).cloned().collect();
        }
        if !connections.by_domain.is_empty() {
            entry.top_domains = connections.by_domain.iter().take(12).cloned().collect();
        }
        self.dirty = true;
        self.tx.send_replace(Arc::new(self.snapshot.clone()));
        if self.last_saved.elapsed().as_secs() >= 45 {
            self.flush();
        }
    }

    pub(super) fn flush(&mut self) {
        if !self.dirty {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&self.snapshot) {
            let _ = vela_config::write_atomic(&self.path, &bytes);
            self.dirty = false;
            self.last_saved = Instant::now();
        }
    }
}

impl Drop for TrafficHistoryTracker {
    fn drop(&mut self) {
        self.flush();
    }
}

fn local_hms() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() % 86_400)
        .unwrap_or(0);
    format!(
        "{:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn utc_today() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    format_ymd(days)
}

fn format_ymd(days: i64) -> String {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub(super) fn demo_dns_stream() -> DnsStreamSnapshot {
    DnsStreamSnapshot {
        events: vec![
            DnsQueryEvent {
                id: 5,
                timestamp: "10:42:19".into(),
                domain: "api.openai.com".into(),
                record_type: "A".into(),
                answer: "198.18.0.42".into(),
                upstream: "FakeIP".into(),
                elapsed_ms: Some(1),
                cached: true,
            },
            DnsQueryEvent {
                id: 4,
                timestamp: "10:42:16".into(),
                domain: "api.github.com".into(),
                record_type: "A".into(),
                answer: "140.82.121.6".into(),
                upstream: "DoH Cloudflare".into(),
                elapsed_ms: Some(24),
                cached: false,
            },
            DnsQueryEvent {
                id: 3,
                timestamp: "10:42:11".into(),
                domain: "www.youtube.com".into(),
                record_type: "HTTPS".into(),
                answer: "198.18.0.19".into(),
                upstream: "FakeIP".into(),
                elapsed_ms: Some(2),
                cached: true,
            },
            DnsQueryEvent {
                id: 2,
                timestamp: "10:42:07".into(),
                domain: "crates.io".into(),
                record_type: "A".into(),
                answer: "13.225.78.90".into(),
                upstream: "DoH Google".into(),
                elapsed_ms: Some(31),
                cached: false,
            },
            DnsQueryEvent {
                id: 1,
                timestamp: "10:42:02".into(),
                domain: "gateway.icloud.com".into(),
                record_type: "A".into(),
                answer: "17.248.192.41".into(),
                upstream: "System DNS".into(),
                elapsed_ms: Some(14),
                cached: false,
            },
        ],
    }
}

pub(super) fn demo_stability() -> StabilitySnapshot {
    let make = |name: &str, samples: &[Option<u32>]| {
        let mut node = NodeStability {
            name: name.into(),
            ..Default::default()
        };
        for &s in samples {
            node.record(s);
        }
        node
    };
    StabilitySnapshot {
        nodes: vec![
            make("JP-01", &[Some(52), Some(56), Some(51), Some(54), Some(53)]),
            make("SG-01", &[Some(68), Some(74), Some(71), Some(69), Some(72)]),
            make("US-01", &[Some(148), Some(165), None, Some(152), Some(158)]),
            make("HK-01", &[Some(38), Some(41), Some(39), Some(42), Some(40)]),
        ],
    }
}

pub(super) fn demo_traffic_history() -> TrafficHistorySnapshot {
    let today_days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() / 86_400) as i64)
        .unwrap_or(20_000);
    let specs: [(u64, u64, u64); 7] = [
        (480 << 20, 2_140 << 20, 1420),
        (390 << 20, 1_850 << 20, 1290),
        (620 << 20, 3_420 << 20, 1980),
        (210 << 20, 980 << 20, 840),
        (510 << 20, 2_760 << 20, 1650),
        (440 << 20, 2_010 << 20, 1340),
        (330 << 20, 1_560 << 20, 1120),
    ];
    let days = specs
        .into_iter()
        .enumerate()
        .map(|(i, (up, down, conns))| DailyTrafficEntry {
            date: format_ymd(today_days - i as i64),
            upload: up,
            download: down,
            connections: conns,
            top_processes: vec![
                TrafficRank {
                    name: "Google Chrome".into(),
                    connections: 420,
                    upload: up / 3,
                    download: down / 2,
                },
                TrafficRank {
                    name: "Code".into(),
                    connections: 210,
                    upload: up / 4,
                    download: down / 5,
                },
                TrafficRank {
                    name: "Safari".into(),
                    connections: 180,
                    upload: up / 6,
                    download: down / 6,
                },
                TrafficRank {
                    name: "cargo".into(),
                    connections: 95,
                    upload: up / 8,
                    download: down / 10,
                },
            ],
            top_domains: vec![
                TrafficRank {
                    name: "github.com".into(),
                    connections: 310,
                    upload: up / 3,
                    download: down / 3,
                },
                TrafficRank {
                    name: "www.youtube.com".into(),
                    connections: 140,
                    upload: up / 10,
                    download: down / 3,
                },
                TrafficRank {
                    name: "api.openai.com".into(),
                    connections: 220,
                    upload: up / 4,
                    download: down / 8,
                },
                TrafficRank {
                    name: "crates.io".into(),
                    connections: 90,
                    upload: up / 12,
                    download: down / 9,
                },
            ],
        })
        .collect();
    TrafficHistorySnapshot { days }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mihomo_dns_log_lines() {
        let parsed = parse_dns_log_line("[DNS] api.github.com --> 140.82.114.6 (18ms)");
        assert!(parsed.is_some());
        if let Some(p) = parsed {
            assert_eq!(p.domain, "api.github.com");
            assert_eq!(p.answer, "140.82.114.6");
            assert_eq!(p.elapsed_ms, Some(18));
        }
    }
}
