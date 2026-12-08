use std::net::IpAddr;
use vela_domain::{DnsRecordType, Provider, Rule, RulePreview, VelaError};

enum Destination {
    Domain(String),
    Address(IpAddr),
}

impl Destination {
    fn parse(input: &str) -> Result<Self, VelaError> {
        let input = input.trim();
        if let Ok(address) = input.parse() {
            return Ok(Self::Address(address));
        }
        let host = vela_mihomo::query_name(input, DnsRecordType::A)
            .ok()
            .filter(|host| host != ".")
            .ok_or_else(|| VelaError::Configuration("enter a domain name or IP address".into()))?;
        Ok(Self::Domain(
            host.trim_end_matches('.').to_ascii_lowercase(),
        ))
    }

    fn domain(&self, test: impl FnOnce(&str) -> bool) -> Option<bool> {
        Some(matches!(self, Self::Domain(host) if test(host)))
    }

    fn cidr(&self, payload: &str) -> Option<bool> {
        let Self::Address(addr) = self else {
            return None;
        };
        let network: ipnet::IpNet = payload.parse().ok()?;
        Some(network.contains(addr))
    }
}

fn has_suffix(host: &str, suffix: &str) -> bool {
    host == suffix
        || host
            .strip_suffix(suffix)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn normalized_kind(kind: &str) -> String {
    kind.replace('-', "").to_ascii_lowercase()
}

fn basic_match(target: &Destination, kind: &str, payload: &str) -> Option<bool> {
    match normalized_kind(kind).as_str() {
        "domain" => target.domain(|host| host.eq_ignore_ascii_case(payload)),
        "domainsuffix" => target.domain(|host| has_suffix(host, &payload.to_ascii_lowercase())),
        "domainkeyword" => target.domain(|host| host.contains(&payload.to_ascii_lowercase())),
        "ipcidr" | "ipcidr6" => target.cidr(payload),
        "match" => Some(true),
        // DNS, geo databases, process metadata and logical groups require
        // information unavailable in an offline domain/IP preview.
        _ => None,
    }
}

fn inline_match(target: &Destination, provider: &Provider) -> Option<bool> {
    let mut unresolved = false;
    let behavior = provider.behavior.to_ascii_lowercase();
    for rule in provider.inline_rules.as_ref()? {
        let matched = match behavior.as_str() {
            "domain" => {
                let rule = rule.to_ascii_lowercase();
                if rule.contains('*') || rule.starts_with('.') {
                    None
                } else if let Some(domain) = rule.strip_prefix("+.") {
                    target.domain(|host| has_suffix(host, domain))
                } else {
                    target.domain(|host| host == rule)
                }
            }
            "ipcidr" => target.cidr(rule),
            "classical" => rule.split_once(',').and_then(|(kind, payload)| {
                let payload = payload.split(',').next()?.trim();
                basic_match(target, kind.trim(), payload)
            }),
            _ => None,
        };
        match matched {
            Some(true) => return Some(true),
            Some(false) => {}
            None => unresolved = true,
        }
    }
    (!unresolved).then_some(false)
}

pub(super) fn preview(
    input: &str,
    rules: &[Rule],
    providers: &[Provider],
) -> Result<RulePreview, VelaError> {
    let target = Destination::parse(input)?;
    let mut preview = RulePreview::default();
    for rule in rules.iter().filter(|rule| !rule.disabled) {
        let matched = if normalized_kind(&rule.kind) == "ruleset" {
            providers
                .iter()
                .find(|provider| provider.name == rule.payload)
                .and_then(|provider| inline_match(&target, provider))
        } else {
            basic_match(&target, &rule.kind, &rule.payload)
        };
        match matched {
            Some(true) => {
                preview.matched = Some(rule.clone());
                break;
            }
            Some(false) => {}
            None => {
                preview.unresolved.get_or_insert_with(|| rule.clone());
            }
        }
    }
    Ok(preview)
}

pub(super) fn mock_providers(kind: vela_domain::ProviderKind) -> Vec<Provider> {
    match kind {
        vela_domain::ProviderKind::Rules => vec![Provider {
            name: "Development Domains".into(),
            source_kind: "Inline".into(),
            behavior: "Domain".into(),
            count: 2,
            inline_rules: Some(vec!["+.github.com".into(), "docs.rs".into()]),
            ..Default::default()
        }],
        vela_domain::ProviderKind::Proxies => vec![Provider {
            name: "Demo Nodes".into(),
            source_kind: "HTTP".into(),
            count: 4,
            usage: Some(vela_domain::SubscriptionUsage {
                download: 2_147_483_648,
                total: Some(53_687_091_200),
                ..Default::default()
            }),
            ..Default::default()
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: &str, payload: &str, policy: &str) -> Rule {
        Rule {
            kind: kind.into(),
            payload: payload.into(),
            policy: policy.into(),
            disabled: false,
        }
    }

    #[test]
    fn previews_rules_in_order_and_preserves_unresolved_candidates() -> Result<(), VelaError> {
        let disabled = Rule {
            disabled: true,
            ..rule("MATCH", "", "REJECT")
        };
        let suffix = rule("DOMAIN-SUFFIX", "example.test", "Proxy");
        let cidr = rule("IPCIDR", "2001:db8::/32", "IPv6");
        let fallback = rule("Match", "", "DIRECT");
        let first = preview("WWW.Example.test.", &[disabled, suffix.clone()], &[])?;
        assert_eq!(first.matched, Some(suffix.clone()));
        assert!(first.unresolved.is_none());
        assert!(
            preview("notexample.test", &[suffix], &[])?
                .matched
                .is_none()
        );
        assert_eq!(
            preview("2001:db8::2", &[cidr.clone(), fallback.clone()], &[])?.matched,
            Some(cidr.clone())
        );
        let domain = preview("example.test", &[cidr.clone(), fallback.clone()], &[])?;
        assert_eq!(domain.unresolved, Some(cidr));
        assert_eq!(domain.matched, Some(fallback));
        assert!(preview("https://example.test/a", &[], &[]).is_err());
        let provider = rule("RuleSet", "Development Domains", "Proxy");
        assert_eq!(
            preview(
                "api.github.com",
                std::slice::from_ref(&provider),
                &mock_providers(vela_domain::ProviderKind::Rules)
            )?
            .matched,
            Some(provider),
        );
        Ok(())
    }
}
