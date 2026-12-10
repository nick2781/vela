use crate::live::disk;
use serde_json::{Value, json};
use std::{fmt::Write as _, fs::File, io::Read as _, path::PathBuf, sync::Arc};
use vela_domain::{DnsAnswer, DnsRecordType, DnsResponse, LogFilter, LogSnapshot, Rule, VelaError};

const MAX_IMPORT_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn mock_query(name: &str, kind: DnsRecordType) -> Result<DnsResponse, VelaError> {
    let name = vela_mihomo::query_name(name, kind)?;
    let data = match kind {
        DnsRecordType::A => "192.0.2.42",
        DnsRecordType::Aaaa => "2001:db8::42",
        DnsRecordType::Cname => "alias.example.test.",
        DnsRecordType::Mx => "10 mail.example.test.",
        DnsRecordType::Ns => "ns1.example.test.",
        DnsRecordType::Txt => "\"Vela offline demo\"",
        DnsRecordType::Ptr => "fixture.example.test.",
        DnsRecordType::Srv => "10 5 443 service.example.test.",
    };
    Ok(DnsResponse {
        status: 0,
        answers: vec![DnsAnswer {
            name,
            record_type: kind.number(),
            ttl: 60,
            data: data.into(),
        }],
    })
}

pub(super) async fn export_logs(
    path: PathBuf,
    snapshot: Arc<LogSnapshot>,
    filter: LogFilter,
) -> Result<(), VelaError> {
    disk(move || {
        let mut output = String::new();
        for entry in snapshot
            .entries
            .iter()
            .filter(|entry| filter.matches(entry))
        {
            let _ = writeln!(
                output,
                "{:06}  {:5}  {}",
                entry.sequence,
                entry.level.name(),
                entry.message
            );
        }
        vela_config::write_atomic(&path, output.as_bytes())
    })
    .await
}

pub(super) async fn export_text(path: PathBuf, content: String) -> Result<(), VelaError> {
    disk(move || vela_config::write_atomic(&path, content.as_bytes())).await
}

pub(super) async fn import_text(path: PathBuf) -> Result<String, VelaError> {
    disk(move || read_bounded_utf8(&path)).await
}

fn read_bounded_utf8(path: &std::path::Path) -> Result<String, VelaError> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|error| VelaError::Io(error.kind().to_string()))?
        .take(MAX_IMPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| VelaError::Io(error.kind().to_string()))?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(VelaError::Configuration(
            "Imported file is too large (max 4 MiB)".into(),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| VelaError::Configuration("Imported file must be UTF-8 text".into()))
}

pub(super) async fn import_rules_file(path: PathBuf) -> Result<Vec<String>, VelaError> {
    disk(move || {
        let source = read_bounded_utf8(&path)?;
        parse_rules_source(&source)
    })
    .await
}

pub(super) fn parse_rules_source(source: &str) -> Result<Vec<String>, VelaError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(VelaError::Configuration("Rules file is empty".into()));
    }
    let mut extracted = Vec::new();
    if let Ok(value) = vela_config::decode_yaml_any(trimmed) {
        if let Some(items) = value.as_array() {
            for item in items {
                if let Some(line) = item.as_str() {
                    extracted.push(line.to_owned());
                }
            }
        } else if let Some(map) = value.as_object() {
            for key in ["rules", "prepend-rules", "payload"] {
                if let Some(items) = map.get(key).and_then(Value::as_array) {
                    for item in items {
                        if let Some(line) = item.as_str() {
                            extracted.push(line.to_owned());
                        }
                    }
                }
            }
        }
    }
    if extracted.is_empty() {
        for line in trimmed.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line
                .strip_prefix("- ")
                .map(str::trim)
                .unwrap_or(line)
                .trim_matches('"')
                .trim_matches('\'');
            if !line.is_empty() {
                extracted.push(line.to_owned());
            }
        }
    }
    let mut rules = Vec::new();
    for raw in extracted {
        let rule = raw.trim();
        if rule.is_empty() {
            continue;
        }
        let Some((kind_raw, rest)) = rule.split_once(',') else {
            return Err(VelaError::Configuration(format!(
                "Invalid rule entry: {rule}"
            )));
        };
        let kind_raw = kind_raw.trim();
        let rest = rest.trim();
        if kind_raw.is_empty()
            || rest.is_empty()
            || !kind_raw
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
        {
            return Err(VelaError::Configuration(format!(
                "Invalid rule entry: {rule}"
            )));
        }
        let payload = rest.split(',').next().map(str::trim).unwrap_or_default();
        let kind = normalize_rule_kind(kind_raw, payload);
        let normalized = format!("{kind},{rest}");
        if !rules.iter().any(|seen: &String| seen == &normalized) {
            rules.push(normalized);
        }
    }
    if rules.is_empty() {
        return Err(VelaError::Configuration(
            "No valid rules found in the selected file".into(),
        ));
    }
    Ok(rules)
}

pub(super) fn replace_imported_rules(
    existing_merge_yaml: &str,
    imported: &[String],
) -> Result<String, VelaError> {
    let mut root = if existing_merge_yaml.trim().is_empty() {
        json!({})
    } else {
        vela_config::decode_yaml(existing_merge_yaml)?
    };
    let map = root
        .as_object_mut()
        .ok_or_else(|| VelaError::Configuration("Profile merge must be a YAML mapping".into()))?;
    let mut unique: Vec<String> = Vec::with_capacity(imported.len());
    for rule in imported {
        if !unique.iter().any(|seen| seen == rule) {
            unique.push(rule.clone());
        }
    }
    map.insert(
        "prepend-rules".into(),
        Value::Array(unique.into_iter().map(Value::String).collect()),
    );
    vela_config::encode_yaml(&root)
}

pub(super) fn prepend_quick_rule(
    existing_merge_yaml: &str,
    rule_line: &str,
) -> Result<(String, usize), VelaError> {
    let parsed = parse_rules_source(rule_line)?;
    let rule = parsed
        .into_iter()
        .next()
        .ok_or_else(|| VelaError::Configuration("Rule entry is empty".into()))?;
    let mut root = if existing_merge_yaml.trim().is_empty() {
        json!({})
    } else {
        vela_config::decode_yaml(existing_merge_yaml)?
    };
    let map = root
        .as_object_mut()
        .ok_or_else(|| VelaError::Configuration("Profile merge must be a YAML mapping".into()))?;
    let mut list: Vec<String> = map
        .get("prepend-rules")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default();
    list.retain(|existing| existing != &rule);
    list.insert(0, rule);
    let count = list.len();
    map.insert(
        "prepend-rules".into(),
        Value::Array(list.into_iter().map(Value::String).collect()),
    );
    Ok((vela_config::encode_yaml(&root)?, count))
}

pub(super) fn clear_imported_rules(existing_merge_yaml: &str) -> Result<String, VelaError> {
    if existing_merge_yaml.trim().is_empty() {
        return Ok(String::new());
    }
    let mut root = vela_config::decode_yaml(existing_merge_yaml)?;
    let map = root
        .as_object_mut()
        .ok_or_else(|| VelaError::Configuration("Profile merge must be a YAML mapping".into()))?;
    map.remove("prepend-rules");
    map.remove("append-rules");
    if map.is_empty() {
        Ok(String::new())
    } else {
        vela_config::encode_yaml(&root)
    }
}

pub(super) fn count_imported_rules(existing_merge_yaml: &str) -> usize {
    if existing_merge_yaml.trim().is_empty() {
        return 0;
    }
    let Ok(root) = vela_config::decode_yaml(existing_merge_yaml) else {
        return 0;
    };
    let Some(map) = root.as_object() else {
        return 0;
    };
    ["prepend-rules", "append-rules"]
        .into_iter()
        .filter_map(|key| map.get(key).and_then(Value::as_array))
        .map(|items| {
            items
                .iter()
                .filter(|item| item.as_str().is_some_and(|rule| !rule.trim().is_empty()))
                .count()
        })
        .sum()
}

pub(super) fn rule_from_line(line: &str) -> Rule {
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    match parts.as_slice() {
        [kind, policy] => Rule {
            kind: (*kind).into(),
            payload: String::new(),
            policy: (*policy).into(),
            disabled: false,
        },
        [kind, payload, policy, ..] => Rule {
            kind: (*kind).into(),
            payload: (*payload).into(),
            policy: (*policy).into(),
            disabled: false,
        },
        _ => Rule {
            kind: "RULE".into(),
            payload: line.into(),
            policy: "DIRECT".into(),
            disabled: false,
        },
    }
}

pub(super) async fn export_rules(path: PathBuf, rules: Vec<Rule>) -> Result<(), VelaError> {
    disk(move || {
        let mut output = String::from("rules:\n");
        for rule in &rules {
            let line = format_rule_entry(rule);
            let encoded = serde_json::to_string(&line).unwrap_or_else(|_| format!("\"{line}\""));
            let _ = writeln!(output, "  - {encoded}");
        }
        vela_config::write_atomic(&path, output.as_bytes())
    })
    .await
}

fn normalize_rule_kind(kind: &str, payload: &str) -> String {
    let compact: String = kind
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    match compact.as_str() {
        "domain" => "DOMAIN".into(),
        "domainsuffix" => "DOMAIN-SUFFIX".into(),
        "domainkeyword" => "DOMAIN-KEYWORD".into(),
        "domainregex" => "DOMAIN-REGEX".into(),
        "domainwildcard" => "DOMAIN-WILDCARD".into(),
        "geosite" => "GEOSITE".into(),
        "geoip" => "GEOIP".into(),
        "ipcidr" => {
            if payload.contains(':') {
                "IP-CIDR6".into()
            } else {
                "IP-CIDR".into()
            }
        }
        "ipcidr6" => "IP-CIDR6".into(),
        "ipsuffix" => "IP-SUFFIX".into(),
        "ipasn" => "IP-ASN".into(),
        "srcgeoip" => "SRC-GEOIP".into(),
        "srcipcidr" => "SRC-IP-CIDR".into(),
        "srcipsuffix" => "SRC-IP-SUFFIX".into(),
        "srcipasn" => "SRC-IP-ASN".into(),
        "srcport" => "SRC-PORT".into(),
        "dstport" => "DST-PORT".into(),
        "inport" => "IN-PORT".into(),
        "intype" => "IN-TYPE".into(),
        "inuser" => "IN-USER".into(),
        "inname" => "IN-NAME".into(),
        "process" | "processname" => "PROCESS-NAME".into(),
        "processnameregex" => "PROCESS-NAME-REGEX".into(),
        "processpath" => "PROCESS-PATH".into(),
        "processpathregex" => "PROCESS-PATH-REGEX".into(),
        "uid" => "UID".into(),
        "network" => "NETWORK".into(),
        "dscp" => "DSCP".into(),
        "ruleset" => "RULE-SET".into(),
        "subrule" | "subrules" => "SUB-RULE".into(),
        "and" => "AND".into(),
        "or" => "OR".into(),
        "not" => "NOT".into(),
        "match" | "final" => "MATCH".into(),
        _ => kind.to_ascii_uppercase(),
    }
}

fn format_rule_entry(rule: &Rule) -> String {
    let kind = normalize_rule_kind(&rule.kind, &rule.payload);
    if rule.payload.is_empty() {
        format!("{kind},{}", rule.policy)
    } else {
        format!("{kind},{},{}", rule.payload, rule.policy)
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) async fn open_data_directory(path: &std::path::Path) -> Result<(), VelaError> {
    let program = if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "explorer.exe"
    };
    let status = tokio::process::Command::new(program)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map_err(|error| VelaError::Io(error.kind().to_string()))?;
    if cfg!(target_os = "macos") && !status.success() {
        return Err(VelaError::Unavailable(
            "Vela data folder could not be opened".into(),
        ));
    }
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(super) async fn open_data_directory(_: &std::path::Path) -> Result<(), VelaError> {
    Err(VelaError::Unavailable(
        "Open data folder is unavailable on this platform".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_domain::{LogEntry, LogLevel};

    #[tokio::test]
    async fn exports_only_rows_visible_in_the_filtered_snapshot()
    -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("filtered.log");
        let snapshot = Arc::new(LogSnapshot {
            entries: vec![
                LogEntry {
                    sequence: 1,
                    level: LogLevel::Info,
                    message: "Started".into(),
                    search_index: "started".into(),
                },
                LogEntry {
                    sequence: 2,
                    level: LogLevel::Warning,
                    message: "Retry in progress".into(),
                    search_index: "retry in progress".into(),
                },
                LogEntry {
                    sequence: 3,
                    level: LogLevel::Warning,
                    message: "Cache unavailable".into(),
                    search_index: "cache unavailable".into(),
                },
            ],
        });
        export_logs(
            path.clone(),
            snapshot,
            LogFilter {
                level: Some(LogLevel::Warning),
                keyword: "retry".into(),
            },
        )
        .await?;
        assert_eq!(
            tokio::fs::read_to_string(path).await?,
            "000002  WARN   Retry in progress\n"
        );
        Ok(())
    }

    #[tokio::test]
    async fn exports_rules_as_valid_yaml_list() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("vela-rules.yaml");
        export_rules(
            path.clone(),
            vec![
                Rule {
                    kind: "DOMAIN-SUFFIX".into(),
                    payload: "github.com".into(),
                    policy: "Proxy".into(),
                    disabled: false,
                },
                Rule {
                    kind: "MATCH".into(),
                    payload: String::new(),
                    policy: "DIRECT".into(),
                    disabled: false,
                },
            ],
        )
        .await?;
        let text = tokio::fs::read_to_string(&path).await?;
        assert!(text.contains("rules:\n"));
        assert!(text.contains("DOMAIN-SUFFIX,github.com,Proxy"));
        assert!(text.contains("MATCH,DIRECT"));
        let imported = import_rules_file(path).await?;
        assert_eq!(
            imported,
            vec!["DOMAIN-SUFFIX,github.com,Proxy", "MATCH,DIRECT"]
        );
        let merged = replace_imported_rules("profile:\n  store-selected: true\n", &imported)?;
        assert!(merged.contains("store-selected"));
        assert!(merged.contains("prepend-rules"));
        assert!(merged.contains("DOMAIN-SUFFIX,github.com,Proxy"));
        assert_eq!(count_imported_rules(&merged), 2);
        let cleared = clear_imported_rules(&merged)?;
        assert!(cleared.contains("store-selected"));
        assert!(!cleared.contains("prepend-rules"));
        assert_eq!(count_imported_rules(&cleared), 0);
        Ok(())
    }

    #[test]
    fn parses_plain_text_rules_and_rejects_invalid_entries() -> Result<(), VelaError> {
        let parsed = parse_rules_source(
            "# comment\nDomain,sub.example.com,DIRECT\nDomainSuffix,example.com,DIRECT\nRuleSet,Local-LAN,DIRECT\nIPCIDR,::1/128,DIRECT\nProcessPathRegex,^/Applications/App,Proxy\nMatch,DIRECT\n",
        )?;
        assert_eq!(
            parsed,
            vec![
                "DOMAIN,sub.example.com,DIRECT",
                "DOMAIN-SUFFIX,example.com,DIRECT",
                "RULE-SET,Local-LAN,DIRECT",
                "IP-CIDR6,::1/128,DIRECT",
                "PROCESS-PATH-REGEX,^/Applications/App,Proxy",
                "MATCH,DIRECT",
            ]
        );
        assert!(parse_rules_source("not a valid rule line").is_err());
        Ok(())
    }
}
