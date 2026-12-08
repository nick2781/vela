use crate::{merge, profiles::LIMIT, script};
use serde_json::{Value, json};
use vela_domain::{
    DiagnosticLevel, ProfileDiagnostic, ProfileDocument, ProfileDocuments, VelaError,
};

pub(crate) fn parse_yaml(source: &str) -> Result<Value, (String, Option<(u32, u32)>)> {
    if source.len() > LIMIT {
        return Err(("Profile is too large".into(), None));
    }
    if source.trim().is_empty() {
        return Ok(json!({}));
    }
    // serde-saphyr expands anchors and merge keys with resource budgets.
    let value: Value = serde_saphyr::from_str(source).map_err(|error| {
        let position = error.location().and_then(|loc| {
            Some((
                u32::try_from(loc.line()).ok()?,
                u32::try_from(loc.column()).ok()?,
            ))
        });
        ("Invalid YAML syntax".into(), position)
    })?;
    if !value.is_object() {
        return Err(("Profile root must be a mapping".into(), Some((1, 1))));
    }
    Ok(value)
}

pub fn compose_documents(
    name: &str,
    documents: &ProfileDocuments,
    injections: Value,
    diagnostics: &mut Vec<ProfileDiagnostic>,
) -> Result<Value, VelaError> {
    let mut value = json!({});
    for document in [
        ProfileDocument::Base,
        ProfileDocument::GlobalMerge,
        ProfileDocument::ProfileMerge,
    ] {
        match parse_yaml(&documents[document]) {
            Ok(yaml) => merge(&mut value, yaml),
            Err((message, position)) => {
                diagnostics.push(ProfileDiagnostic {
                    document: Some(document),
                    level: DiagnosticLevel::Error,
                    position,
                    message: message.clone(),
                });
                return Err(VelaError::Configuration(message));
            }
        }
    }
    for document in [
        ProfileDocument::GlobalScript,
        ProfileDocument::ProfileScript,
    ] {
        script::apply(
            &mut value,
            name,
            &documents[document],
            document,
            diagnostics,
        )?;
    }
    let document = ProfileDocument::LocalHosts;
    match parse_yaml(&documents[document]).and_then(|hosts| {
        validate_hosts(&hosts)
            .map(|()| hosts)
            .map_err(|message| (message, None))
    }) {
        Ok(hosts) if hosts.as_object().is_some_and(|hosts| !hosts.is_empty()) => {
            merge(&mut value, json!({"hosts": hosts}));
        }
        Ok(_) => {}
        Err((message, position)) => {
            diagnostics.push(ProfileDiagnostic {
                document: Some(document),
                level: DiagnosticLevel::Error,
                position,
                message: message.clone(),
            });
            return Err(VelaError::Configuration(message));
        }
    }
    validate_port(&value)?;
    merge(&mut value, injections);
    validate_port(&value)?;
    Ok(value)
}

fn validate_hosts(hosts: &Value) -> Result<(), String> {
    use std::net::IpAddr;
    let entries = hosts
        .as_object()
        .ok_or_else(|| "Hosts must be a YAML mapping".to_owned())?;
    for (name, value) in entries {
        let valid_name = |name: &str| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '.' | '*' | '+' | '_' | '-'))
        };
        if !valid_name(name.trim()) {
            return Err("Invalid host name in local hosts".into());
        }
        let valid = match value {
            Value::String(address) => address.parse::<IpAddr>().is_ok() || valid_name(address),
            Value::Array(addresses) => {
                !addresses.is_empty()
                    && addresses.iter().all(|address| {
                        address
                            .as_str()
                            .is_some_and(|address| address.parse::<IpAddr>().is_ok())
                    })
            }
            _ => false,
        };
        if !valid {
            return Err(format!(
                "Host {name} must map to an IP address, a list of IP addresses or a domain"
            ));
        }
    }
    Ok(())
}

fn validate_port(value: &Value) -> Result<(), VelaError> {
    if value.get("mixed-port").is_some_and(|port| {
        port.as_u64()
            .is_none_or(|port| !(1..=65535).contains(&port))
    }) {
        return Err(VelaError::Configuration(
            "mixed-port must be between 1 and 65535".into(),
        ));
    }
    Ok(())
}

pub fn encode_yaml(value: &Value) -> Result<String, VelaError> {
    serde_saphyr::to_string(value)
        .map_err(|_| VelaError::Configuration("cannot serialize configuration".into()))
}

pub fn effective_preview(mut value: Value) -> Result<String, VelaError> {
    if let Some(object) = value.as_object_mut() {
        object.remove("secret");
    }
    encode_yaml(&value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_global_and_profile_scripts_after_merge_and_before_injections()
    -> Result<(), VelaError> {
        let documents = ProfileDocuments {
            base: "mixed-port: 7890\nsteps: [base]\nhosts: {preserved.test: 192.0.2.2}".into(),
            global_merge: "steps: [global-merge]".into(),
            profile_merge: "steps: [profile-merge]".into(),
            global_script: "function main(c, name) { c.steps.push(name); return c; }".into(),
            profile_script: "function main(c) { console.warn('override applied'); c.steps.push('profile-js'); c['mixed-port']=1234; c.hosts['local.test'] = '192.0.2.11'; return c; }".into(),
            local_hosts: "local.test: ['192.0.2.12', '2001:db8::1']".into(),
        };
        let mut diagnostics = Vec::new();
        let value = compose_documents(
            "Fixture",
            &documents,
            json!({"mixed-port": 4321, "secret": "hidden"}),
            &mut diagnostics,
        )?;
        assert_eq!(
            value["steps"],
            json!(["profile-merge", "Fixture", "profile-js"])
        );
        assert_eq!(value["mixed-port"], 4321);
        assert_eq!(
            value["hosts"]["local.test"],
            json!(["192.0.2.12", "2001:db8::1"])
        );
        assert_eq!(value["hosts"]["preserved.test"], "192.0.2.2");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "override applied");
        assert_eq!(
            diagnostics[0].document,
            Some(ProfileDocument::ProfileScript)
        );
        assert!(!effective_preview(value)?.contains("hidden"));
        Ok(())
    }

    #[test]
    fn reports_yaml_position_and_terminates_runaway_script() {
        let mut diagnostics = Vec::new();
        let mut documents = ProfileDocuments {
            base: "mode: rule\nrules: [\n".into(),
            ..Default::default()
        };
        assert!(compose_documents("Fixture", &documents, json!({}), &mut diagnostics).is_err());
        assert_eq!(
            diagnostics.first().and_then(|entry| entry.document),
            Some(ProfileDocument::Base)
        );
        assert!(
            diagnostics
                .first()
                .is_some_and(|entry| entry.position.is_some())
        );

        documents.base = "mode: rule".into();
        documents.profile_script = "function main(c) { while (true) {} }".into();
        diagnostics.clear();
        assert!(compose_documents("Fixture", &documents, json!({}), &mut diagnostics).is_err());
        assert!(diagnostics.first().is_some_and(|entry| {
            entry.document == Some(ProfileDocument::ProfileScript)
                && (entry.message.contains("limit") || entry.message.contains("budget"))
        }));
    }
}
