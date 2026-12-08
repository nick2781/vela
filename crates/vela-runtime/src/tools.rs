use crate::live::disk;
use std::{fmt::Write as _, path::PathBuf, sync::Arc};
use vela_domain::{DnsAnswer, DnsRecordType, DnsResponse, LogFilter, LogSnapshot, Rule, VelaError};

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

fn format_rule_entry(rule: &Rule) -> String {
    if rule.payload.is_empty() {
        format!("{},{}", rule.kind, rule.policy)
    } else {
        format!("{},{},{}", rule.kind, rule.payload, rule.policy)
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
        let text = tokio::fs::read_to_string(path).await?;
        assert!(text.contains("rules:\n"));
        assert!(text.contains("DOMAIN-SUFFIX,github.com,Proxy"));
        assert!(text.contains("MATCH,DIRECT"));
        Ok(())
    }
}
