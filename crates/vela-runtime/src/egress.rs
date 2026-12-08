use reqwest::Client;
use serde_json::Value;
use std::time::{Duration, Instant};
use vela_domain::{EgressReport, ExitAddress, ServiceCheck, ServiceStatus, VelaError};

const GEOLOCATION: &str = "https://ipwho.is/?fields=success,ip,country,region,city,connection";
const SERVICES: [(&str, &str); 5] = [
    ("YouTube", "https://www.youtube.com/generate_204"),
    ("Netflix", "https://www.netflix.com/title/81215567"),
    ("ChatGPT", "https://chatgpt.com/"),
    ("OpenAI API", "https://api.openai.com/v1/models"),
    ("Claude API", "https://api.anthropic.com/v1/models"),
];

pub(super) async fn check(port: u16) -> Result<EgressReport, VelaError> {
    let proxy = reqwest::Proxy::http(format!("http://127.0.0.1:{port}"))
        .map_err(|_| VelaError::Transport)?;
    let client = Client::builder()
        .no_proxy()
        .proxy(proxy)
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(vela_domain::USER_AGENT)
        .build()
        .map_err(|_| VelaError::Transport)?;
    let (address, checks) = tokio::join!(
        address(&client, GEOLOCATION),
        futures_util::future::join_all(
            SERVICES
                .into_iter()
                .map(|(name, url)| probe(&client, name, url))
        )
    );
    Ok(EgressReport { address, checks })
}

async fn address(client: &Client, endpoint: &str) -> Result<ExitAddress, VelaError> {
    let mut response = client
        .get(endpoint)
        .send()
        .await
        .map_err(|_| VelaError::Transport)?;
    let status = response.status();
    if !status.is_success() {
        return Err(VelaError::Controller {
            status: status.as_u16(),
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| VelaError::Transport)? {
        if bytes.len() + chunk.len() > 32 * 1024 {
            return Err(VelaError::Response);
        }
        bytes.extend_from_slice(&chunk);
    }
    let data = serde_json::from_slice(&bytes).map_err(|_| VelaError::Response)?;
    decode_address(data)
}

fn decode_address(data: Value) -> Result<ExitAddress, VelaError> {
    if data["success"].as_bool() != Some(true) {
        return Err(VelaError::Response);
    }
    let ip = data["ip"]
        .as_str()
        .and_then(|ip| ip.parse().ok())
        .ok_or(VelaError::Response)?;
    let mut location = Vec::new();
    for field in ["city", "region", "country"] {
        if let Some(value) = data[field].as_str().filter(|text| !text.trim().is_empty())
            && !location.contains(&value)
        {
            location.push(value);
        }
    }
    let network = &data["connection"];
    Ok(ExitAddress {
        ip,
        location: location.join(", "),
        network: network["org"]
            .as_str()
            .or_else(|| network["isp"].as_str())
            .unwrap_or_default()
            .into(),
        asn: network["asn"].as_u64().filter(|&asn| asn > 0),
    })
}

async fn probe(client: &Client, service: &'static str, endpoint: &str) -> ServiceCheck {
    let start = Instant::now();
    let mut request = client.get(endpoint);
    if service == "Claude API" {
        request = request.header("anthropic-version", "2023-06-01");
    }
    let response = request.send().await;
    let http_status = response.ok().map(|response| response.status().as_u16());
    let status = match http_status {
        Some(200..=399) => ServiceStatus::Reachable,
        Some(401) => ServiceStatus::LoginRequired,
        Some(403 | 451) => ServiceStatus::Restricted,
        Some(_) => ServiceStatus::Unconfirmed,
        None => ServiceStatus::Unreachable,
    };
    ServiceCheck {
        service,
        status,
        http_status,
        elapsed_ms: start.elapsed().as_millis() as u64,
    }
}

pub(super) fn demo() -> EgressReport {
    EgressReport {
        address: Ok(ExitAddress {
            ip: std::net::Ipv4Addr::new(192, 0, 2, 24).into(),
            location: "Demo".into(),
            network: "Vela Demo Network".into(),
            asn: Some(64_496),
        }),
        checks: SERVICES
            .into_iter()
            .enumerate()
            .map(|(i, (service, _))| ServiceCheck {
                service,
                status: if i >= 3 {
                    ServiceStatus::LoginRequired
                } else {
                    ServiceStatus::Reachable
                },
                http_status: Some(if i >= 3 { 401 } else { 200 }),
                elapsed_ms: 50 + i as u64 * 15,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    #[tokio::test]
    async fn sends_probes_through_explicit_proxy_and_defers_redirects()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let proxy = reqwest::Proxy::http(format!("http://{}", server.local_addr()?))?;
        let server = tokio::spawn(async move {
            let (mut client, _) = server.accept().await?;
            let mut request = [0; 1024];
            let count = client.read(&mut request).await?;
            assert!(request[..count].starts_with(b"GET http://fixture.invalid/check "));
            client.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://another.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            ).await
        });
        let client = Client::builder()
            .no_proxy()
            .proxy(proxy)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()?;
        let outcome = probe(&client, "Fixture", "http://fixture.invalid/check").await;
        assert_eq!(outcome.http_status, Some(302));
        assert_eq!(outcome.status, ServiceStatus::Reachable);
        server.await??;
        let value = serde_json::json!({
            "success": true, "ip": "2001:db8::1", "city":"Tokyo", "region":"Tokyo",
            "country":"Japan", "connection": {"asn":64496,"org":"Fixture"}
        });
        let decoded = decode_address(value)?;
        assert_eq!(decoded.location, "Tokyo, Japan");
        assert_eq!(decoded.asn, Some(64496));
        Ok(())
    }
}
