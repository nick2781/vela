use crate::TrafficRank;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const DNS_STREAM_CAPACITY: usize = 300;
pub const STABILITY_SAMPLE_CAPACITY: usize = 20;
pub const HISTORY_DAYS_CAPACITY: usize = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsQueryEvent {
    pub id: u64,
    pub timestamp: String,
    pub domain: String,
    pub record_type: String,
    pub answer: String,
    pub upstream: String,
    pub elapsed_ms: Option<u64>,
    pub cached: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DnsStreamSnapshot {
    pub events: Vec<DnsQueryEvent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeStability {
    pub name: String,
    pub samples: Vec<Option<u32>>,
    pub avg_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub success_pct: u8,
    pub checks: u32,
}

impl NodeStability {
    pub fn record(&mut self, sample: Option<u32>) {
        self.samples.push(sample);
        if self.samples.len() > STABILITY_SAMPLE_CAPACITY {
            let excess = self.samples.len() - STABILITY_SAMPLE_CAPACITY;
            self.samples.drain(..excess);
        }
        self.checks = self.checks.saturating_add(1);
        self.recompute();
    }

    pub fn recompute(&mut self) {
        let total = self.samples.len();
        if total == 0 {
            self.avg_ms = None;
            self.jitter_ms = None;
            self.success_pct = 0;
            return;
        }
        let ok: Vec<u32> = self.samples.iter().copied().flatten().collect();
        self.success_pct = ((ok.len() * 100) / total) as u8;
        if ok.is_empty() {
            self.avg_ms = None;
            self.jitter_ms = None;
            return;
        }
        let sum: u64 = ok.iter().map(|&v| u64::from(v)).sum();
        let avg = (sum / ok.len() as u64) as u32;
        self.avg_ms = Some(avg);
        if ok.len() >= 2 {
            let diff_sum: u64 = ok
                .windows(2)
                .map(|pair| u64::from(pair[0].abs_diff(pair[1])))
                .sum();
            self.jitter_ms = Some((diff_sum / (ok.len() - 1) as u64) as u32);
        } else {
            self.jitter_ms = Some(0);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StabilitySnapshot {
    pub nodes: Vec<NodeStability>,
}

impl StabilitySnapshot {
    pub fn for_node(&self, name: &str) -> Option<&NodeStability> {
        self.nodes.iter().find(|n| n.name == name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyTrafficEntry {
    pub date: String,
    pub upload: u64,
    pub download: u64,
    pub connections: u64,
    pub top_processes: Vec<TrafficRank>,
    pub top_domains: Vec<TrafficRank>,
}

impl DailyTrafficEntry {
    pub fn total(&self) -> u64 {
        self.upload.saturating_add(self.download)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficHistorySnapshot {
    /// Sorted newest date first (YYYY-MM-DD).
    pub days: Vec<DailyTrafficEntry>,
}

impl TrafficHistorySnapshot {
    pub fn today(&self) -> Option<&DailyTrafficEntry> {
        self.days.first()
    }

    pub fn window_totals(&self, max_days: usize) -> (u64, u64, u64) {
        let mut up = 0_u64;
        let mut down = 0_u64;
        let mut conns = 0_u64;
        for day in self.days.iter().take(max_days) {
            up = up.saturating_add(day.upload);
            down = down.saturating_add(day.download);
            conns = conns.saturating_add(day.connections);
        }
        (up, down, conns)
    }

    pub fn window_top_processes(&self, max_days: usize) -> Vec<TrafficRank> {
        merge_ranks(
            self.days
                .iter()
                .take(max_days)
                .flat_map(|d| d.top_processes.iter()),
        )
    }

    pub fn window_top_domains(&self, max_days: usize) -> Vec<TrafficRank> {
        merge_ranks(
            self.days
                .iter()
                .take(max_days)
                .flat_map(|d| d.top_domains.iter()),
        )
    }
}

fn merge_ranks<'a>(ranks: impl Iterator<Item = &'a TrafficRank>) -> Vec<TrafficRank> {
    let mut map: HashMap<&'a str, TrafficRank> = HashMap::new();
    for rank in ranks {
        let entry = map
            .entry(rank.name.as_str())
            .or_insert_with(|| TrafficRank {
                name: rank.name.clone(),
                ..Default::default()
            });
        entry.connections = entry.connections.saturating_add(rank.connections);
        entry.upload = entry.upload.saturating_add(rank.upload);
        entry.download = entry.download.saturating_add(rank.download);
    }
    let mut list: Vec<TrafficRank> = map.into_values().collect();
    list.sort_unstable_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.name.cmp(&b.name)));
    list.truncate(20);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_node_stability_average_jitter_and_success() {
        let mut node = NodeStability {
            name: "JP-01".into(),
            ..Default::default()
        };
        node.record(Some(80));
        node.record(Some(100));
        node.record(None);
        node.record(Some(90));
        assert_eq!(node.checks, 4);
        assert_eq!(node.success_pct, 75);
        assert_eq!(node.avg_ms, Some(90));
        assert_eq!(node.jitter_ms, Some(15));
    }
}
