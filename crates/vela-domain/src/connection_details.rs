use crate::{Connection, ConnectionSnapshot};
use std::{net::IpAddr, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionStart {
    pub unix_ms: i64,
    pub local_time: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionRow {
    Active(usize),
    Closed(usize),
}

impl ConnectionRow {
    pub fn get(self, snapshot: &ConnectionSnapshot) -> Option<&Connection> {
        match self {
            Self::Active(index) => snapshot.active.get(index),
            Self::Closed(index) => snapshot.history.get(index),
        }
    }

    pub fn is_closed(self) -> bool {
        matches!(self, Self::Closed(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionFacet {
    pub name: String,
    pub active: usize,
    pub closed: usize,
}

impl Connection {
    pub fn duration_at(&self, observed_ms: i64) -> Option<Duration> {
        let start = self.started.as_ref()?.unix_ms;
        let milliseconds = self
            .ended_at_ms
            .unwrap_or(observed_ms)
            .saturating_sub(start);
        Some(Duration::from_millis(
            u64::try_from(milliseconds).unwrap_or(0),
        ))
    }

    /// A plain Mihomo rule expression suitable for copying into a configuration.
    pub fn rule_draft(&self, policy: &str) -> Option<String> {
        let policy = policy.trim();
        if policy.is_empty() || policy.contains(',') || policy.chars().any(char::is_control) {
            return None;
        }
        let host = self.host.trim().trim_end_matches('.');
        match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => Some(format!("IP-CIDR,{ip}/32,{policy},no-resolve")),
            Ok(IpAddr::V6(ip)) => Some(format!("IP-CIDR6,{ip}/128,{policy},no-resolve")),
            Err(_)
                if !host.is_empty()
                    && host
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '-' | '_')) =>
            {
                Some(format!("DOMAIN,{host},{policy}"))
            }
            Err(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_closed_duration_and_formats_ipv6_drafts() {
        let connection = Connection {
            host: "2001:db8::7".into(),
            started: Some(ConnectionStart {
                unix_ms: 1000,
                local_time: "00:00:01".into(),
            }),
            ended_at_ms: Some(3750),
            ..Default::default()
        };
        assert_eq!(
            connection.duration_at(8000),
            Some(Duration::from_millis(2750))
        );
        assert_eq!(
            connection.rule_draft("DIRECT").as_deref(),
            Some("IP-CIDR6,2001:db8::7/128,DIRECT,no-resolve")
        );
        assert_eq!(connection.rule_draft("DIRECT\nMATCH"), None);
    }
}
