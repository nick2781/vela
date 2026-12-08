use url::Url;

pub struct SubscriptionLink {
    pub source: String,
    pub origin: String,
    pub name: String,
}

impl SubscriptionLink {
    pub fn parse(value: &str) -> Option<Self> {
        if value.len() > 8192 {
            return None;
        }
        let link = Url::parse(value).ok()?;
        if !matches!(link.scheme(), "clash" | "gale" | "vela")
            || link.host_str() != Some("install-config")
            || !matches!(link.path(), "" | "/")
            || link.port().is_some()
            || !link.username().is_empty()
            || link.password().is_some()
            || link.fragment().is_some()
        {
            return None;
        }
        let mut source = None;
        let mut name = None;
        for (key, value) in link.query_pairs() {
            match key.as_ref() {
                "url" if source.is_none() => source = Some(value.into_owned()),
                "name" if name.is_none() => name = Some(value.into_owned()),
                "url" | "name" => return None,
                _ => {}
            }
        }
        let source = source?;
        if source.chars().any(char::is_control) {
            return None;
        }
        let url = Url::parse(&source).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let name = name.unwrap_or_default();
        if name.len() > 256 || name.chars().any(char::is_control) {
            return None;
        }
        Some(Self {
            source: url.to_string(),
            origin: url.origin().ascii_serialization(),
            name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_subscription_link_without_exposing_its_token_in_origin() -> anyhow::Result<()>
    {
        let Some(link) = SubscriptionLink::parse(
            "clash://install-config?url=https%3A%2F%2Fexample.com%3A8443%2Fsub%3Ftoken%3Da%252Bb&name=%E6%B5%8B%E8%AF%95",
        ) else {
            anyhow::bail!("valid legacy link rejected");
        };
        assert_eq!(link.source, "https://example.com:8443/sub?token=a%2Bb");
        assert_eq!(link.origin, "https://example.com:8443");
        assert_eq!(link.name, "测试");
        for scheme in ["clash", "gale", "vela"] {
            let url = format!("{scheme}://install-config?url=https://example.com");
            assert!(SubscriptionLink::parse(&url).is_some());
        }
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_or_unsupported_links() {
        for link in [
            "vela://install-config?url=file:///tmp/profile.yaml",
            "vela://install-config?url=https://token@example.com",
            "vela://install-config?url=https://example.com&url=https://example.org",
            "vela://install-config?url=https://example.com%0a",
            "vela://install-config/path?url=https://example.com",
            "vela://other?url=https://example.com",
        ] {
            assert!(SubscriptionLink::parse(link).is_none());
        }
    }
}
