use crate::Connection;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnectionSearch {
    address: String,
    process: String,
    rule: String,
    policy: String,
    all: String,
}

impl From<&Connection> for ConnectionSearch {
    fn from(connection: &Connection) -> Self {
        let address = connection.address().to_lowercase();
        let process = connection.process.to_lowercase();
        let rule = format!("{} {}", connection.rule, connection.rule_payload).to_lowercase();
        let policy = connection.chains.join(" ").to_lowercase();
        let all = format!(
            "{address} {process} {rule} {policy} {} {} {} {}",
            connection.protocol().label().to_lowercase(),
            connection.network.to_lowercase(),
            connection.process_path.to_lowercase(),
            connection.inbound.to_lowercase()
        );
        Self {
            address,
            process,
            rule,
            policy,
            all,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Any,
    Host,
    Process,
    Rule,
    Policy,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct ConnectionQuery(Vec<(Field, String)>);

impl ConnectionQuery {
    /// Multiple terms must match. Quotes keep spaces within a term.
    pub fn parse(text: &str) -> Self {
        let mut query = Self::default();
        let mut token = String::new();
        let mut in_quotes = false;
        for character in text.chars() {
            match character {
                '"' => in_quotes = !in_quotes,
                character if character.is_whitespace() && !in_quotes => query.push(&mut token),
                character => token.push(character),
            }
        }
        query.push(&mut token);
        query
    }

    fn push(&mut self, token: &mut String) {
        let term = std::mem::take(token).to_lowercase();
        let (field, value) = match term.split_once(':') {
            Some(("host", value)) => (Field::Host, value),
            Some(("process", value)) => (Field::Process, value),
            Some(("rule", value)) => (Field::Rule, value),
            Some(("policy", value)) => (Field::Policy, value),
            _ => (Field::Any, term.as_str()),
        };
        if !value.is_empty() {
            self.0.push((field, value.to_owned()));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn matches(&self, indexed: &ConnectionSearch) -> bool {
        self.0.iter().all(|(field, needle)| {
            let text = match field {
                Field::Any => &indexed.all,
                Field::Host => &indexed.address,
                Field::Process => &indexed.process,
                Field::Rule => &indexed.rule,
                Field::Policy => &indexed.policy,
            };
            text.contains(needle)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_terms_to_prepared_fields() {
        let connection = Connection {
            host: "example.test".into(),
            port: 443,
            process: "Safari Web Content".into(),
            network: "TCP".into(),
            rule: "DomainSuffix".into(),
            rule_payload: "example.test".into(),
            chains: vec!["Proxy".into(), "HK-01".into()],
            ..Default::default()
        };
        let indexed = ConnectionSearch::from(&connection);
        assert!(
            ConnectionQuery::parse("tcp Host:EXAMPLE.test:443 rule:suffix policy:hk-01")
                .matches(&indexed)
        );
        assert!(
            ConnectionQuery::parse("process:\"safari web\" example.test:443").matches(&indexed)
        );
        assert!(!ConnectionQuery::parse("process:Proxy").matches(&indexed));
        assert!(!ConnectionQuery::parse("rule:tcp").matches(&indexed));
    }
}
