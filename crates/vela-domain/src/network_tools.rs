use crate::LogEntry;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DnsRecordType {
    #[default]
    A,
    Aaaa,
    Cname,
    Mx,
    Ns,
    Txt,
    Ptr,
    Srv,
}

impl DnsRecordType {
    pub const ALL: [Self; 8] = [
        Self::A,
        Self::Aaaa,
        Self::Cname,
        Self::Mx,
        Self::Ns,
        Self::Txt,
        Self::Ptr,
        Self::Srv,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::Aaaa => "AAAA",
            Self::Cname => "CNAME",
            Self::Mx => "MX",
            Self::Ns => "NS",
            Self::Txt => "TXT",
            Self::Ptr => "PTR",
            Self::Srv => "SRV",
        }
    }

    pub fn number(self) -> u16 {
        match self {
            Self::A => 1,
            Self::Ns => 2,
            Self::Cname => 5,
            Self::Ptr => 12,
            Self::Mx => 15,
            Self::Txt => 16,
            Self::Aaaa => 28,
            Self::Srv => 33,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct DnsAnswer {
    pub name: String,
    #[serde(rename = "type")]
    pub record_type: u16,
    #[serde(rename = "TTL")]
    pub ttl: u32,
    pub data: String,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct DnsResponse {
    #[serde(rename = "Status")]
    pub status: u16,
    #[serde(rename = "Answer", default)]
    pub answers: Vec<DnsAnswer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolverCache {
    Dns,
    FakeIp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warning,
    Error,
    Other,
}

impl LogLevel {
    pub const KNOWN: [Self; 4] = [Self::Debug, Self::Info, Self::Warning, Self::Error];

    pub fn from_controller(value: &str) -> Self {
        match value.to_ascii_lowercase().as_str() {
            "debug" | "trace" => Self::Debug,
            "info" => Self::Info,
            "warning" | "warn" => Self::Warning,
            "error" | "fatal" => Self::Error,
            _ => Self::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARN",
            Self::Error => "ERROR",
            Self::Other => "OTHER",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LogFilter {
    pub level: Option<LogLevel>,
    pub keyword: String,
}

impl LogFilter {
    pub fn matches(&self, entry: &LogEntry) -> bool {
        self.level.is_none_or(|level| entry.level == level)
            && entry.search_index.contains(&self.keyword)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitAddress {
    pub ip: std::net::IpAddr,
    pub location: String,
    pub network: String,
    pub asn: Option<u64>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceCategory {
    Ai,
    Streaming,
    Developer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceStatus {
    Reachable,
    LoginRequired,
    Restricted,
    Unconfirmed,
    Unreachable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceCheck {
    pub category: ServiceCategory,
    pub service: &'static str,
    pub endpoint: &'static str,
    pub status: ServiceStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
}

#[derive(Debug)]
pub struct EgressReport {
    pub proxy_name: Option<String>,
    pub address: Result<ExitAddress, crate::VelaError>,
    pub direct_address: Result<ExitAddress, crate::VelaError>,
    pub checks: Vec<ServiceCheck>,
}

impl EgressReport {
    pub fn reachable_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| {
                matches!(
                    c.status,
                    ServiceStatus::Reachable | ServiceStatus::LoginRequired
                )
            })
            .count()
    }

    pub fn average_latency_ms(&self) -> Option<u64> {
        let mut sum = 0_u64;
        let mut count = 0_u64;
        for check in &self.checks {
            if check.http_status.is_some() {
                sum = sum.saturating_add(check.elapsed_ms);
                count += 1;
            }
        }
        (count > 0).then(|| sum / count)
    }

    pub fn proxy_differs_from_direct(&self) -> Option<bool> {
        match (&self.address, &self.direct_address) {
            (Ok(proxy), Ok(direct)) => Some(proxy.ip != direct.ip),
            _ => None,
        }
    }

    pub fn format_report(&self) -> String {
        let mut out = String::from("Vela Connectivity Report\n========================\n");
        let fmt_exit = |label: &str, res: &Result<ExitAddress, crate::VelaError>| match res {
            Ok(addr) => {
                let asn = addr.asn.map_or_else(String::new, |asn| format!("AS{asn} "));
                format!(
                    "{label}: {} | {} | {}{} ({} ms)\n",
                    addr.ip,
                    if addr.location.is_empty() {
                        "—"
                    } else {
                        &addr.location
                    },
                    asn,
                    if addr.network.is_empty() {
                        "—"
                    } else {
                        &addr.network
                    },
                    addr.elapsed_ms,
                )
            }
            Err(err) => format!("{label}: error ({err})\n"),
        };
        out.push_str(&fmt_exit("Proxy Exit", &self.address));
        out.push_str(&fmt_exit("Direct Exit", &self.direct_address));
        out.push_str("\nServices:\n");
        for check in &self.checks {
            let status = match check.status {
                ServiceStatus::Reachable => "OK",
                ServiceStatus::LoginRequired => "AUTH",
                ServiceStatus::Restricted => "RESTRICTED",
                ServiceStatus::Unconfirmed => "UNKNOWN",
                ServiceStatus::Unreachable => "UNREACHABLE",
            };
            let code = check
                .http_status
                .map_or_else(|| "—".into(), |code| code.to_string());
            out.push_str(&format!(
                "- {:<16} {:<12} HTTP {:<4} {} ms\n",
                check.service, status, code, check.elapsed_ms
            ));
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointProbeLeg {
    pub status: ServiceStatus,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub redirect: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndpointProbeReport {
    pub target: String,
    pub proxy: EndpointProbeLeg,
    pub direct: EndpointProbeLeg,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LanProxy {
    pub address: std::net::SocketAddrV4,
    pub password: String,
    pub qr: Vec<Vec<bool>>,
}

impl LanProxy {
    pub const USERNAME: &str = "vela";

    pub fn url(&self) -> String {
        format!(
            "http://{}:{}@{}",
            Self::USERNAME,
            self.password,
            self.address
        )
    }
}

impl std::fmt::Debug for LanProxy {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LanProxy")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}
