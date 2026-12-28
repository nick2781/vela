use reqwest::Client;
use serde_json::Value;
use std::time::{Duration, Instant};
use vela_domain::{
    EgressReport, EndpointProbeLeg, EndpointProbeReport, ExitAddress, ServiceCategory,
    ServiceCheck, ServiceStatus, VelaError,
};

const GEOLOCATION_PRIMARY: &str =
    "https://ipwho.is/?fields=success,ip,country,region,city,connection";
const GEOLOCATION_FALLBACK: &str = "https://ipapi.co/json/";

const SERVICES: [(ServiceCategory, &str, &str); 12] = [
    // AI
    (ServiceCategory::Ai, "ChatGPT", "https://chatgpt.com/"),
    (
        ServiceCategory::Ai,
        "OpenAI API",
        "https://api.openai.com/v1/models",
    ),
    (
        ServiceCategory::Ai,
        "Claude",
        "https://api.anthropic.com/v1/models",
    ),
    (
        ServiceCategory::Ai,
        "Gemini",
        "https://generativelanguage.googleapis.com/",
    ),
    (
        ServiceCategory::Ai,
        "GitHub Copilot",
        "https://api.githubcopilot.com/_ping",
    ),
    // Streaming
    (
        ServiceCategory::Streaming,
        "YouTube",
        "https://www.youtube.com/generate_204",
    ),
    (
        ServiceCategory::Streaming,
        "Netflix",
        "https://www.netflix.com/title/81215567",
    ),
    (
        ServiceCategory::Streaming,
        "Spotify",
        "https://open.spotify.com/",
    ),
    (
        ServiceCategory::Streaming,
        "Disney+",
        "https://www.disneyplus.com/",
    ),
    // Developer & Web
    (
        ServiceCategory::Developer,
        "GitHub",
        "https://api.github.com/zen",
    ),
    (
        ServiceCategory::Developer,
        "Cloudflare",
        "https://cp.cloudflare.com/generate_204",
    ),
    (
        ServiceCategory::Developer,
        "Google",
        "https://www.gstatic.com/generate_204",
    ),
];

fn proxy_client(port: u16) -> Result<Client, VelaError> {
    let proxy = reqwest::Proxy::http(format!("http://127.0.0.1:{port}"))
        .map_err(|_| VelaError::Transport)?;
    Client::builder()
        .no_proxy()
        .proxy(proxy)
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(vela_domain::USER_AGENT)
        .build()
        .map_err(|_| VelaError::Transport)
}

fn direct_client() -> Result<Client, VelaError> {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(vela_domain::USER_AGENT)
        .build()
        .map_err(|_| VelaError::Transport)
}

pub(super) async fn check(port: u16) -> Result<EgressReport, VelaError> {
    let proxied = proxy_client(port)?;
    let direct = direct_client()?;
    let (address, direct_address, checks) = tokio::join!(
        lookup_exit_address(&proxied),
        lookup_exit_address(&direct),
        futures_util::future::join_all(
            SERVICES
                .into_iter()
                .map(|(category, name, url)| probe(&proxied, category, name, url))
        )
    );
    Ok(EgressReport {
        proxy_name: None,
        address,
        direct_address,
        checks,
    })
}

pub(super) async fn check_for_proxy(
    client: &vela_engine::EngineClient,
    proxy_name: String,
) -> Result<EgressReport, VelaError> {
    let direct = direct_client()?;
    let (direct_address, checks) = tokio::join!(
        lookup_exit_address(&direct),
        futures_util::future::join_all(SERVICES.into_iter().map(
            |(category, service, endpoint)| {
                let name = proxy_name.clone();
                async move {
                    let start = Instant::now();
                    match client.delay_url(&name, endpoint).await {
                        Ok(ms) => ServiceCheck {
                            category,
                            service,
                            endpoint,
                            status: ServiceStatus::Reachable,
                            http_status: Some(200),
                            elapsed_ms: u64::from(ms),
                        },
                        Err(_) => ServiceCheck {
                            category,
                            service,
                            endpoint,
                            status: ServiceStatus::Unreachable,
                            http_status: None,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                        },
                    }
                }
            }
        ))
    );
    Ok(EgressReport {
        proxy_name: Some(proxy_name),
        address: Err(VelaError::Unavailable(
            "Per-node probe uses Concord delay API (no exit IP lookup required)".into(),
        )),
        direct_address,
        checks,
    })
}

pub(super) fn demo_for_proxy(proxy_name: String) -> EgressReport {
    let mut report = demo();
    report.proxy_name = Some(proxy_name.clone());
    if let Ok(addr) = &mut report.address {
        addr.location = format!("{proxy_name} Edge");
    }
    report
}

pub(super) fn normalize_probe_target(raw: &str) -> Result<String, VelaError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(VelaError::Configuration(
            "Enter a domain or URL to test".into(),
        ));
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&candidate)
        .map_err(|_| VelaError::Configuration("Enter a valid HTTP or HTTPS URL".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(VelaError::Configuration(
            "Only http:// and https:// endpoints can be tested".into(),
        ));
    }
    Ok(parsed.into())
}

pub(super) async fn probe_endpoint(
    port: u16,
    target: &str,
) -> Result<EndpointProbeReport, VelaError> {
    let url = normalize_probe_target(target)?;
    let proxied = proxy_client(port)?;
    let direct = direct_client()?;
    let (proxy, direct) = tokio::join!(probe_leg(&proxied, &url), probe_leg(&direct, &url));
    Ok(EndpointProbeReport {
        target: url,
        proxy,
        direct,
    })
}

async fn lookup_exit_address(client: &Client) -> Result<ExitAddress, VelaError> {
    let start = Instant::now();
    if let Ok(data) = fetch_json(client, GEOLOCATION_PRIMARY).await
        && let Ok(addr) = decode_ipwhois(data, start.elapsed().as_millis() as u64)
    {
        return Ok(addr);
    }
    let fallback_start = Instant::now();
    let data = fetch_json(client, GEOLOCATION_FALLBACK).await?;
    decode_ipapi(data, fallback_start.elapsed().as_millis() as u64)
}

async fn fetch_json(client: &Client, endpoint: &str) -> Result<Value, VelaError> {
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
    serde_json::from_slice(&bytes).map_err(|_| VelaError::Response)
}

fn join_location(parts: [&Option<&str>; 3]) -> String {
    let mut location = Vec::new();
    for value in parts.into_iter().flatten() {
        let trimmed = value.trim();
        if !trimmed.is_empty() && !location.contains(&trimmed) {
            location.push(trimmed);
        }
    }
    location.join(", ")
}

fn decode_ipwhois(data: Value, elapsed_ms: u64) -> Result<ExitAddress, VelaError> {
    if data["success"].as_bool() != Some(true) {
        return Err(VelaError::Response);
    }
    let ip = data["ip"]
        .as_str()
        .and_then(|ip| ip.parse().ok())
        .ok_or(VelaError::Response)?;
    let location = join_location([
        &data["city"].as_str(),
        &data["region"].as_str(),
        &data["country"].as_str(),
    ]);
    let network = &data["connection"];
    Ok(ExitAddress {
        ip,
        location,
        network: network["org"]
            .as_str()
            .or_else(|| network["isp"].as_str())
            .unwrap_or_default()
            .into(),
        asn: network["asn"].as_u64().filter(|&asn| asn > 0),
        elapsed_ms,
    })
}

fn decode_ipapi(data: Value, elapsed_ms: u64) -> Result<ExitAddress, VelaError> {
    let ip = data["ip"]
        .as_str()
        .and_then(|ip| ip.parse().ok())
        .ok_or(VelaError::Response)?;
    let location = join_location([
        &data["city"].as_str(),
        &data["region"].as_str(),
        &data["country_name"].as_str(),
    ]);
    let asn = data["asn"]
        .as_str()
        .and_then(|raw| raw.trim_start_matches("AS").parse::<u64>().ok())
        .filter(|&asn| asn > 0);
    Ok(ExitAddress {
        ip,
        location,
        network: data["org"].as_str().unwrap_or_default().into(),
        asn,
        elapsed_ms,
    })
}

fn classify_http_status(http_status: Option<u16>) -> ServiceStatus {
    match http_status {
        Some(200..=399) => ServiceStatus::Reachable,
        Some(401) => ServiceStatus::LoginRequired,
        Some(403 | 451) => ServiceStatus::Restricted,
        Some(_) => ServiceStatus::Unconfirmed,
        None => ServiceStatus::Unreachable,
    }
}

async fn probe(
    client: &Client,
    category: ServiceCategory,
    service: &'static str,
    endpoint: &'static str,
) -> ServiceCheck {
    let start = Instant::now();
    let mut request = client.get(endpoint);
    if service == "Claude" {
        request = request.header("anthropic-version", "2023-06-01");
    }
    let response = request.send().await;
    let http_status = response.ok().map(|response| response.status().as_u16());
    ServiceCheck {
        category,
        service,
        endpoint,
        status: classify_http_status(http_status),
        http_status,
        elapsed_ms: start.elapsed().as_millis() as u64,
    }
}

async fn probe_leg(client: &Client, endpoint: &str) -> EndpointProbeLeg {
    let start = Instant::now();
    let response = client.get(endpoint).send().await;
    let (http_status, redirect) = match response {
        Ok(resp) => {
            let code = resp.status().as_u16();
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            (Some(code), location)
        }
        Err(_) => (None, None),
    };
    EndpointProbeLeg {
        status: classify_http_status(http_status),
        http_status,
        elapsed_ms: start.elapsed().as_millis() as u64,
        redirect,
    }
}

pub(super) fn demo() -> EgressReport {
    EgressReport {
        proxy_name: None,
        address: Ok(ExitAddress {
            ip: std::net::Ipv4Addr::new(198, 51, 100, 42).into(),
            location: "Tokyo, Japan".into(),
            network: "Vela Edge SG/JP".into(),
            asn: Some(64_496),
            elapsed_ms: 82,
        }),
        direct_address: Ok(ExitAddress {
            ip: std::net::Ipv4Addr::new(192, 0, 2, 18).into(),
            location: "Shanghai, China".into(),
            network: "Local ISP Demo".into(),
            asn: Some(64_510),
            elapsed_ms: 34,
        }),
        checks: SERVICES
            .into_iter()
            .enumerate()
            .map(|(i, (category, service, endpoint))| {
                let (status, code) = match service {
                    "OpenAI API" | "Claude" => (ServiceStatus::LoginRequired, Some(401)),
                    "Disney+" => (ServiceStatus::Restricted, Some(403)),
                    _ => (ServiceStatus::Reachable, Some(200)),
                };
                ServiceCheck {
                    category,
                    service,
                    endpoint,
                    status,
                    http_status: code,
                    elapsed_ms: 54 + (i as u64 * 17) % 190,
                }
            })
            .collect(),
    }
}

pub(super) fn demo_probe(target: &str) -> Result<EndpointProbeReport, VelaError> {
    let url = normalize_probe_target(target)?;
    Ok(EndpointProbeReport {
        target: url,
        proxy: EndpointProbeLeg {
            status: ServiceStatus::Reachable,
            http_status: Some(200),
            elapsed_ms: 88,
            redirect: None,
        },
        direct: EndpointProbeLeg {
            status: ServiceStatus::Unreachable,
            http_status: None,
            elapsed_ms: 1420,
            redirect: None,
        },
    })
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
        let outcome = probe(
            &client,
            ServiceCategory::Developer,
            "Fixture",
            "http://fixture.invalid/check",
        )
        .await;
        assert_eq!(outcome.http_status, Some(302));
        assert_eq!(outcome.status, ServiceStatus::Reachable);
        server.await??;

        let value = serde_json::json!({
            "success": true, "ip": "2001:db8::1", "city":"Tokyo", "region":"Tokyo",
            "country":"Japan", "connection": {"asn":64496,"org":"Fixture"}
        });
        let decoded = decode_ipwhois(value, 42)?;
        assert_eq!(decoded.location, "Tokyo, Japan");
        assert_eq!(decoded.asn, Some(64496));
        assert_eq!(decoded.elapsed_ms, 42);

        let fallback = serde_json::json!({
            "ip": "198.51.100.1", "city":"Singapore", "region":"Singapore",
            "country_name":"Singapore", "asn":"AS13335", "org":"Cloudflare"
        });
        let decoded_fb = decode_ipapi(fallback, 55)?;
        assert_eq!(decoded_fb.asn, Some(13335));
        assert_eq!(decoded_fb.location, "Singapore");

        assert_eq!(normalize_probe_target("github.com")?, "https://github.com/");
        assert!(normalize_probe_target("ftp://example.com").is_err());
        Ok(())
    }
}
