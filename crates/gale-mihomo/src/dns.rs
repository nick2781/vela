use crate::MihomoClient;
use gale_domain::{DnsRecordType, DnsResponse, GaleError, ResolverCache};
use hyper::Method;
use std::net::IpAddr;

impl MihomoClient {
    pub async fn query_dns(
        &self,
        name: &str,
        record_type: DnsRecordType,
    ) -> Result<DnsResponse, GaleError> {
        let name = query_name(name, record_type)?;
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("name", &name)
            .append_pair("type", record_type.name())
            .finish();
        let response = self
            .request(Method::GET, &format!("/dns/query?{query}"), None)
            .await?;
        serde_json::from_value(response).map_err(|_| GaleError::Response)
    }

    pub async fn flush_resolver_cache(&self, cache: ResolverCache) -> Result<(), GaleError> {
        let endpoint = match cache {
            ResolverCache::Dns => "/cache/dns/flush",
            ResolverCache::FakeIp => "/cache/fakeip/flush",
        };
        self.request(Method::POST, endpoint, None).await.map(|_| ())
    }
}

pub fn query_name(name: &str, record_type: DnsRecordType) -> Result<String, GaleError> {
    let name = name.trim();
    if record_type == DnsRecordType::Ptr
        && let Ok(address) = name.parse::<IpAddr>()
    {
        return Ok(match address {
            IpAddr::V4(address) => {
                let [a, b, c, d] = address.octets();
                format!("{d}.{c}.{b}.{a}.in-addr.arpa.")
            }
            IpAddr::V6(address) => {
                let mut name = String::with_capacity(73);
                use std::fmt::Write as _;
                for byte in address.octets().into_iter().rev() {
                    let _ = write!(name, "{:x}.{:x}.", byte & 0x0f, byte >> 4);
                }
                name.push_str("ip6.arpa.");
                name
            }
        });
    }
    if name == "." {
        return Ok(name.into());
    }
    let invalid =
        || GaleError::Configuration("enter a valid DNS name or an IP address for PTR".into());
    if name.is_empty()
        || name.len() > 1024
        || name.contains(&['%', '/', '\\', '?', '#', ':', '@', '\0'][..])
    {
        return Err(invalid());
    }
    let url::Host::Domain(host) = url::Host::parse(name).map_err(|_| invalid())? else {
        return Err(invalid());
    };
    let labels = host.strip_suffix('.').unwrap_or(&host);
    if labels.len() > 253
        || labels.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
    {
        return Err(invalid());
    }
    Ok(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_builds_reverse_queries() -> Result<(), GaleError> {
        assert_eq!(
            query_name("例子.test", DnsRecordType::A)?,
            "xn--fsqu00a.test"
        );
        assert_eq!(
            query_name("192.0.2.8", DnsRecordType::Ptr)?,
            "8.2.0.192.in-addr.arpa."
        );
        assert!(query_name("2001:db8::1", DnsRecordType::Ptr)?.starts_with("1.0.0.0."));
        assert!(query_name("foo.test&type=MX", DnsRecordType::A).is_err());
        Ok(())
    }
}
