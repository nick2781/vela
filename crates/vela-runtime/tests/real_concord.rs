//! Opt-in acceptance against a real Concord binary.
//! Uses temporary Vela data, loopback ports and explicit per-request proxies.
use std::{path::PathBuf, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use vela_config::{DIRECT_PROFILE, DownloadedProfile, ProfileRepository};
use vela_domain::{
    AppCommand, DnsRecordType, OutboundMode, ProfileDocument, ProfileEdit, ProviderKind,
    ResolverCache,
};
use vela_runtime::{RuntimeEngine, RuntimeHandle, RuntimeOptions};

fn test_concord_executable() -> Result<PathBuf, Box<dyn std::error::Error>> {
    Ok(PathBuf::from(
        std::env::var_os("VELA_TEST_CONCORD")
            .or_else(|| std::env::var_os("VELA_TEST_MIHOMO"))
            .ok_or("set VELA_TEST_CONCORD")?,
    ))
}

async fn ready(
    handle: &RuntimeHandle,
    condition: impl Fn(&vela_domain::SettingsSnapshot) -> bool,
) -> Result<(), Box<dyn std::error::Error>> {
    ready_before(handle, Duration::from_secs(20), condition).await
}

async fn ready_before(
    handle: &RuntimeHandle,
    timeout: Duration,
    condition: impl Fn(&vela_domain::SettingsSnapshot) -> bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = handle.settings.clone();
    tokio::time::timeout(timeout, async {
        while !condition(&settings.borrow_and_update()) {
            settings.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn repairs_a_missing_managed_mixed_listener() -> Result<(), Box<dyn std::error::Error>> {
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root.clone()),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |state| state.connected && state.mixed_port != 0).await?;
    let port = handle.settings.borrow().mixed_port;
    let config = vela_config::decode_yaml(
        &tokio::fs::read_to_string(root.join("runtime-config.yaml")).await?,
    )?;
    let addr = config["external-controller"]
        .as_str()
        .ok_or("missing controller address")?;
    let secret = config["secret"].as_str();
    let controller = vela_engine::EngineClient::new(
        vela_engine::ControllerEndpoint::parse(&format!("http://{addr}"))?,
        secret,
    )?;
    controller.set_mixed_port(0).await?;
    assert_eq!(controller.configs().await?["mixed-port"], 0);

    handle.send(AppCommand::Refresh)?;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if controller.configs().await?["mixed-port"] == port
                && tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .is_ok()
            {
                return Ok::<(), vela_domain::VelaError>(());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    assert!(!handle.settings.borrow().system_proxy);
    assert!(!handle.settings.borrow().tun);
    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn desktop_preferences_survive_runtime_restart() -> Result<(), Box<dyn std::error::Error>> {
    use vela_domain::{DesktopSetting, LanguagePreference, ThemePreference};
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let start = || {
        RuntimeEngine::start_options(RuntimeOptions {
            core_path: Some(executable.clone()),
            data_home: Some(directory.path().join("vela")),
            ..Default::default()
        })
    };
    let engine = start()?;
    ready(&engine.handle, |state| state.connected).await?;
    for setting in [
        DesktopSetting::Theme(ThemePreference::Dark),
        DesktopSetting::Language(LanguagePreference::ZhCn),
        DesktopSetting::KeepRunning(true),
        DesktopSetting::MenuBarRates(true),
    ] {
        engine.handle.send(AppCommand::UpdateDesktop(setting))?;
    }
    // Quit immediately. Already queued preferences are flushed before shutdown.
    engine.handle.shutdown().await;
    drop(engine);
    let restarted = start()?;
    ready(&restarted.handle, |state| state.connected).await?;
    let desktop = restarted.handle.settings.borrow().desktop.clone();
    assert_eq!(desktop.theme, ThemePreference::Dark);
    assert_eq!(desktop.language, LanguagePreference::ZhCn);
    assert!(desktop.keep_running && desktop.menu_bar_rates);
    restarted.handle.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn isolates_bad_nodes_and_applies_surge_sgmodule_against_real_concord()
-> Result<(), Box<dyn std::error::Error>> {
    let executable = PathBuf::from(
        std::env::var_os("VELA_TEST_CONCORD")
            .or_else(|| std::env::var_os("VELA_TEST_MIHOMO"))
            .ok_or("set VELA_TEST_CONCORD")?,
    );
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let direct_id = repo.import(
        "Direct".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: DIRECT_PROFILE.into(),
            subscription: None,
        },
    )?;
    let bad_node_id = repo.import(
        "BadNodeTest".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: "mixed-port: 7890\nmode: rule\nproxies:\n  - name: Good-SS\n    type: ss\n    server: 198.51.100.1\n    port: 443\n    cipher: aes-128-gcm\n    password: test\n  - name: Bad-Node\n    type: nonexistent-proto\n    server: 198.51.100.2\n    port: 443\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [Good-SS, Bad-Node, DIRECT]\nrules:\n  - MATCH,Proxy\n".into(),
            subscription: None,
        },
    )?;
    repo.select(&direct_id)?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root.clone()),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected).await?;

    // 1. Import a Surge .sgmodule and verify Concord merges its rule live.
    let module_path = directory.path().join("demo.sgmodule");
    tokio::fs::write(
        &module_path,
        "#!name=Vela Test Module\n#!desc=Blocks ads.test\n\n[Rule]\nDOMAIN-SUFFIX,ads.vela.test,REJECT\n",
    )
    .await?;
    handle.send(AppCommand::ImportRouteModule {
        source: module_path.to_string_lossy().into_owned(),
        name: String::new(),
    })?;
    ready_before(handle, Duration::from_secs(10), |settings| {
        !settings.busy && (!settings.route_modules.is_empty() || settings.error.is_some())
    })
    .await?;
    assert_eq!(
        handle.settings.borrow().error,
        None,
        "unexpected error after importing route module"
    );
    assert_eq!(
        handle.settings.borrow().route_modules[0].name,
        "Vela Test Module"
    );
    assert!(
        handle
            .rules
            .borrow()
            .rules
            .iter()
            .any(|r| r.payload == "ads.vela.test"),
        "expected Concord to merge .sgmodule [Rule] into active rules"
    );

    // 2. Activate a profile containing an unsupported node type and verify
    // Concord isolates the bad node with a structured warning instead of failing the profile.
    handle.send(AppCommand::ActivateProfile { id: bad_node_id })?;
    ready_before(handle, Duration::from_secs(10), |settings| {
        !settings.busy && (!settings.core_warnings.is_empty() || settings.error.is_some())
    })
    .await?;
    assert_eq!(
        handle.settings.borrow().error,
        None,
        "unexpected error after activating profile with quarantined node"
    );
    assert!(
        handle
            .settings
            .borrow()
            .core_warnings
            .iter()
            .any(|w| w.code == "proxy_quarantined" && w.subject_name.as_deref() == Some("Bad-Node")),
        "expected structured proxy_quarantined warning for Bad-Node"
    );
    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn editor_validates_reloads_and_retains_previous_configuration()
-> Result<(), Box<dyn std::error::Error>> {
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let id = repo.import(
        "Editor fixture".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: DIRECT_PROFILE.into(),
            subscription: None,
        },
    )?;
    repo.select(&id)?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root.clone()),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected).await?;
    let before = repo.runtime_payload()?;
    let port = handle.settings.borrow().mixed_port;
    let workspace = handle.open_profile_editor(id.clone()).await?;
    assert_eq!(workspace.documents.base, DIRECT_PROFILE);
    assert!(
        workspace
            .effective
            .as_deref()
            .is_some_and(|yaml| !yaml.contains("secret:"))
    );

    for source in ["rules: [\n", "rules: ['MATCH,NONEXISTENT-EDITOR-POLICY']\n"] {
        let result = handle
            .save_profile_document(ProfileEdit {
                id: id.clone(),
                document: ProfileDocument::ProfileMerge,
                previous: String::new(),
                source: source.into(),
            })
            .await?;
        assert!(result.effective.is_none());
        assert!(!result.diagnostics.is_empty());
        assert_eq!(repo.runtime_payload()?, before);
        assert!(
            repo.editor_workspace(&id)?
                .documents
                .profile_merge
                .is_empty()
        );
    }

    let source =
        "function main(config, name) { console.log(name); config.mode = 'direct'; return config; }";
    let result = handle
        .save_profile_document(ProfileEdit {
            id: id.clone(),
            document: ProfileDocument::GlobalScript,
            previous: String::new(),
            source: source.into(),
        })
        .await?;
    assert!(result.reloaded && result.validated_by_core);
    assert_eq!(
        result
            .diagnostics
            .first()
            .map(|entry| entry.message.as_str()),
        Some("Editor fixture")
    );
    assert_eq!(handle.settings.borrow().mode, OutboundMode::Direct);
    assert_eq!(handle.settings.borrow().mixed_port, port);
    assert_eq!(repo.editor_workspace(&id)?.documents.global_script, source);
    let saved = repo.runtime_payload()?;
    assert_ne!(saved, before);

    let conflict = handle
        .save_profile_document(ProfileEdit {
            id,
            document: ProfileDocument::GlobalScript,
            previous: String::new(),
            source: String::new(),
        })
        .await;
    assert!(conflict.is_err());
    assert_eq!(repo.runtime_payload()?, saved);
    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn queries_dns_and_flushes_caches_over_the_managed_controller()
-> Result<(), Box<dyn std::error::Error>> {
    let executable = test_concord_executable()?;
    let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let address = upstream.local_addr()?;
    let upstream_task = tokio::spawn(async move {
        let mut packet = [0_u8; 512];
        while let Ok((size, peer)) = upstream.recv_from(&mut packet).await {
            let Some(question_length) = packet
                .get(12..size)
                .and_then(|q| q.iter().position(|&byte| byte == 0).map(|n| n + 5))
            else {
                continue;
            };
            let Some(question) = packet.get(12..12 + question_length) else {
                continue;
            };
            // Reply with one A record. Copy the transaction ID and question.
            let mut response = vec![packet[0], packet[1], 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
            response.extend_from_slice(question);
            response.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 42]);
            let _ = upstream.send_to(&response, peer).await;
        }
    });
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let profile = repo.import(
        "DNS fixture".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: DIRECT_PROFILE.replace(
                "  enable: false",
                &format!(
                    "  enable: true\n  enhanced-mode: fake-ip\n  nameserver:\n    - udp://{address}"
                ),
            ),
            subscription: None,
        },
    )?;
    repo.select(&profile)?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected).await?;
    let response = handle
        .query_dns("vela-fixture.test".into(), DnsRecordType::A)
        .await?;
    assert_eq!(response.status, 0);
    assert!(
        response
            .answers
            .iter()
            .any(|answer| answer.ttl == 60 && answer.data == "192.0.2.42")
    );
    let selected = handle
        .profiles
        .borrow()
        .selected
        .clone()
        .ok_or("missing profile")?;
    let workspace = handle.open_profile_editor(selected.clone()).await?;
    let invalid = handle
        .save_profile_document(ProfileEdit {
            id: selected.clone(),
            document: ProfileDocument::LocalHosts,
            previous: workspace.documents[ProfileDocument::LocalHosts].clone(),
            source: "vela-fixture.test: [null]".into(),
        })
        .await?;
    assert!(invalid.effective_hosts.is_none());
    let mapping = "vela-fixture.test: 127.0.0.1\n";
    let saved = handle
        .save_profile_document(ProfileEdit {
            id: selected,
            document: ProfileDocument::LocalHosts,
            previous: workspace.documents[ProfileDocument::LocalHosts].clone(),
            source: mapping.into(),
        })
        .await?;
    assert!(saved.reloaded);
    assert!(
        saved
            .effective_hosts
            .is_some_and(|yaml| yaml.contains("127.0.0.1"))
    );
    assert_eq!(
        std::fs::read_to_string(repo.root().join("hosts.yaml"))?,
        mapping
    );
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = origin.local_addr()?.port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await?;
        let mut request = [0_u8; 1024];
        if stream.read(&mut request).await? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\nhosts-ok")
            .await
    });
    let mixed_port = handle.settings.borrow().mixed_port;
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::http(format!(
            "http://127.0.0.1:{mixed_port}"
        ))?)
        .timeout(Duration::from_secs(5))
        .build()?;
    let answer = client
        .get(format!("http://vela-fixture.test:{port}/"))
        .send()
        .await?
        .text()
        .await?;
    assert_eq!(answer, "hosts-ok");
    server.await??;
    handle.flush_resolver_cache(ResolverCache::Dns).await?;
    handle.flush_resolver_cache(ResolverCache::FakeIp).await?;
    handle.shutdown().await;
    upstream_task.abort();
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn previews_and_refreshes_rule_and_proxy_providers() -> Result<(), Box<dyn std::error::Error>>
{
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let nodes = "proxies:\n  - {name: Local A, type: http, server: 127.0.0.1, port: 1}\n";
    std::fs::write(root.join("nodes.yaml"), nodes)?;
    std::fs::write(root.join("trusted.yaml"), "payload:\n  - '+.native.test'\n")?;
    let id = repo.import(
        "Provider fixture".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: r#"
rule-providers:
  Trusted Domains:
    type: file
    behavior: domain
    path: ./trusted.yaml
proxy-providers:
  Local Nodes:
    type: file
    path: ./nodes.yaml
proxy-groups:
  - name: Local Proxy
    type: select
    use: [Local Nodes]
rules:
  - DOMAIN-SUFFIX,inline.test,REJECT
  - RULE-SET,Trusted Domains,REJECT
  - MATCH,DIRECT
"#
            .into(),
            subscription: None,
        },
    )?;
    repo.select(&id)?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root.clone()),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected).await?;
    let rules = handle
        .providers(ProviderKind::Rules, Some("Trusted Domains".into()))
        .await?;
    assert!(
        rules
            .iter()
            .any(|provider| provider.name == "Trusted Domains" && provider.count == 1)
    );
    let preview = handle.preview_rule("sub.inline.test".into()).await?;
    assert!(preview.unresolved.is_none());
    assert!(preview.matched.is_some_and(|rule| rule.policy == "REJECT"));
    let ruleset_preview = handle.preview_rule("sub.native.test".into()).await?;
    assert!(
        ruleset_preview
            .unresolved
            .is_some_and(|rule| rule.payload == "Trusted Domains" && rule.policy == "REJECT")
    );
    let proxies = handle.providers(ProviderKind::Proxies, None).await?;
    assert!(
        proxies
            .iter()
            .any(|provider| provider.name == "Local Nodes" && provider.count == 1)
    );
    std::fs::write(
        root.join("nodes.yaml"),
        format!("{nodes}  - {{name: Local B, type: http, server: 127.0.0.1, port: 2}}\n"),
    )?;
    let refreshed = handle
        .providers(ProviderKind::Proxies, Some("Local Nodes".into()))
        .await?;
    assert!(
        refreshed
            .iter()
            .any(|provider| provider.name == "Local Nodes" && provider.count == 2)
    );
    handle.shutdown().await;
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn sidecar_import_validate_reload_switch_and_forward()
-> Result<(), Box<dyn std::error::Error>> {
    let executable = test_concord_executable()?;
    let dir = tempfile::Builder::new()
        .prefix("vela-e2e-")
        .tempdir_in(std::env::temp_dir())?;
    let root = dir.path().join("vela");
    let port_reservation = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = port_reservation.local_addr()?.port();
    let repository = ProfileRepository::open(root.clone())?;
    let id = repository.import(
        "Direct fixture".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: DIRECT_PROFILE.replace("7890", &port.to_string()),
            subscription: None,
        },
    )?;
    repository.select(&id)?;
    drop(port_reservation);
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root.clone()),
        ..Default::default()
    })?;
    let handle = engine.handle.clone();
    ready(&handle, |s| s.connected).await?;
    assert_eq!(handle.settings.borrow().mixed_port, port);
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = origin.local_addr()?;
    let subscription = DIRECT_PROFILE.replace("7890", &port.to_string()).replace(
        "  - MATCH,Proxy",
        &format!("  - DST-PORT,{},Proxy\n  - MATCH,DIRECT", address.port()),
    );
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = origin.accept().await {
            let subscription = subscription.clone();
            tokio::spawn(async move {
                let mut bytes = [0_u8; 4096];
                let count = stream.read(&mut bytes).await.unwrap_or_default();
                let (body, extra) = if bytes[..count].starts_with(b"GET /subscription") {
                    (
                        subscription.as_str(),
                        "subscription-userinfo: upload=123; download=456; total=10000; expire=2000000000\r\n",
                    )
                } else {
                    ("vela-proxy-ok", "")
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::http(format!("http://127.0.0.1:{port}"))?)
        .timeout(Duration::from_secs(5))
        .build()?;
    let url = format!("http://{address}/through-mihomo");
    assert_eq!(
        client.get(&url).send().await?.text().await?,
        "vela-proxy-ok"
    );

    handle.send(AppCommand::SelectProxy {
        group: "Proxy".into(),
        node: "REJECT".into(),
    })?;
    let mut proxies = handle.proxies.clone();
    tokio::time::timeout(Duration::from_secs(5), async {
        while proxies
            .borrow_and_update()
            .groups
            .iter()
            .find(|g| g.name == "Proxy")
            .is_none_or(|g| g.selected != "REJECT")
        {
            proxies.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    assert!(match client.get(&url).send().await {
        Ok(response) => !response.status().is_success(),
        Err(_) => true,
    });
    handle.send(AppCommand::SelectProxy {
        group: "Proxy".into(),
        node: "DIRECT".into(),
    })?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while proxies
            .borrow_and_update()
            .groups
            .iter()
            .find(|g| g.name == "Proxy")
            .is_none_or(|g| g.selected != "DIRECT")
        {
            proxies.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    assert_eq!(
        client.get(&url).send().await?.text().await?,
        "vela-proxy-ok"
    );
    handle.send(AppCommand::SetMode(OutboundMode::Direct))?;
    ready(&handle, |s| s.mode == OutboundMode::Direct && !s.busy).await?;

    // Import through the same command path used by the Profiles UI.
    let invalid = dir.path().join("invalid-rule.yaml");
    tokio::fs::write(
        &invalid,
        format!("mixed-port: {port}\nrules: [MATCH,DOES_NOT_EXIST]\n"),
    )
    .await?;
    handle.send(AppCommand::ImportProfile {
        name: "Invalid rule".into(),
        source: invalid.to_string_lossy().into(),
    })?;
    let mut profiles = handle.profiles.clone();
    tokio::time::timeout(Duration::from_secs(5), async {
        while profiles.borrow_and_update().profiles.len() < 2 {
            profiles.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    let bad_id = profiles
        .borrow()
        .profiles
        .iter()
        .find(|p| p.name == "Invalid rule")
        .ok_or("missing imported profile")?
        .id
        .clone();
    let before = tokio::fs::read(root.join("runtime-config.yaml")).await?;
    handle.send(AppCommand::ActivateProfile { id: bad_id })?;
    ready(&handle, |s| s.error.is_some() && !s.busy).await?;
    assert_eq!(handle.profiles.borrow().selected.as_ref(), Some(&id));
    assert_eq!(
        tokio::fs::read(root.join("runtime-config.yaml")).await?,
        before
    );
    assert_eq!(
        client.get(&url).send().await?.text().await?,
        "vela-proxy-ok"
    );
    assert!(!handle.settings.borrow().system_proxy);
    handle.send(AppCommand::ImportProfile {
        name: "HTTP subscription".into(),
        source: format!("http://{address}/subscription?token=fixture"),
    })?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while profiles.borrow_and_update().profiles.len() < 3 {
            profiles.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    let subscription = profiles
        .borrow()
        .profiles
        .iter()
        .find(|p| p.name == "HTTP subscription")
        .ok_or("missing subscription")?
        .clone();
    assert_eq!(
        subscription.subscription.as_ref().map(|u| u.download),
        Some(456)
    );
    let active_id = subscription.id.clone();
    handle.send(AppCommand::ActivateProfile {
        id: subscription.id,
    })?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while profiles.borrow_and_update().selected.as_ref() != Some(&active_id) {
            profiles.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    ready(&handle, |s| s.mode == OutboundMode::Rule && !s.busy).await?;
    assert_eq!(
        client.get(&url).send().await?.text().await?,
        "vela-proxy-ok"
    );
    #[cfg(target_os = "macos")]
    let system_proxy_result = if std::env::var_os("VELA_VERIFY_MACOS_SYSTEM_PROXY").is_some() {
        verify_macos_system_proxy(&handle, &repository, &url).await
    } else {
        Ok(())
    };
    tokio::time::timeout(Duration::from_secs(5), handle.shutdown()).await?;
    #[cfg(target_os = "macos")]
    system_proxy_result?;
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
    );
    server.abort();
    eprintln!(
        "real Mihomo passed: UDS, owned sidecar, DIRECT/REJECT forwarding, mode, HTTP subscription, usage header, hot reload, native validation, rollback and shutdown"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires explicit VELA_VERIFY_HOST_LAN opt-in and a private IPv4 interface"]
async fn authenticates_lan_sharing_and_closes_the_listener()
-> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("VELA_VERIFY_HOST_LAN").is_none() {
        return Ok(());
    }
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(directory.path().join("vela")),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected && !settings.busy).await?;
    handle.send(AppCommand::SetLanSharing(true))?;
    ready(handle, |settings| {
        !settings.busy && (settings.lan_proxy.is_some() || settings.error.is_some())
    })
    .await?;
    let share = handle
        .settings
        .borrow()
        .lan_proxy
        .clone()
        .ok_or_else(|| handle.settings.borrow().error.clone().unwrap_or_default())?;
    assert!(share.address.ip().is_private());
    assert!(!share.qr.is_empty());
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let target = format!("http://{}/", origin.local_addr()?);
    let server = tokio::spawn(async move {
        let (mut stream, _) = origin.accept().await?;
        let mut request = [0_u8; 1024];
        if stream.read(&mut request).await? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nlan-ok")
            .await
    });
    let proxy = reqwest::Proxy::http(format!("http://{}", share.address))?;
    let client = |proxy| {
        reqwest::Client::builder()
            .no_proxy()
            .proxy(proxy)
            .timeout(Duration::from_secs(3))
            .build()
    };
    assert_eq!(
        client(proxy.clone())?
            .get(&target)
            .send()
            .await?
            .status()
            .as_u16(),
        407
    );
    let auth = proxy.basic_auth(vela_domain::LanProxy::USERNAME, &share.password);
    assert_eq!(
        client(auth)?.get(&target).send().await?.text().await?,
        "lan-ok"
    );
    server.await??;
    handle.send(AppCommand::SetLanSharing(false))?;
    ready(handle, |settings| {
        !settings.busy && settings.lan_proxy.is_none()
    })
    .await?;
    assert!(tokio::net::TcpStream::connect(share.address).await.is_err());
    assert!(handle.settings.borrow().connected);
    handle.shutdown().await;
    Ok(())
}

/// Explicit native acceptance. The default suite never changes OS proxy settings.
#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires VELA_VERIFY_MACOS_SYSTEM_PROXY and a host without an active system proxy"]
async fn restores_macos_proxy_after_runtime_is_dropped() -> Result<(), Box<dyn std::error::Error>> {
    use vela_platform::{PlatformSystemProxy, SystemProxy as _};
    if std::env::var_os("VELA_VERIFY_MACOS_SYSTEM_PROXY").is_none() {
        return Ok(());
    }
    let before = read_macos_proxy()?;
    if macos_proxy_enabled(&before) {
        return Err("macOS recovery acceptance requires a host with no enabled proxy".into());
    }
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let start = || {
        RuntimeEngine::start_options(RuntimeOptions {
            core_path: Some(executable.clone()),
            data_home: Some(root.clone()),
            ..Default::default()
        })
    };
    let engine = start()?;
    ready(&engine.handle, |settings| settings.connected).await?;
    engine.handle.send(AppCommand::SetSystemProxy(true))?;
    let result: Result<(), Box<dyn std::error::Error>> = async {
        ready(&engine.handle, |settings| {
            settings.system_proxy && !settings.busy || settings.error.is_some()
        })
        .await?;
        if !macos_proxy_enabled(&read_macos_proxy()?) || repo.proxy_journal()?.is_none() {
            return Err("the test proxy did not start".into());
        }
        // Drop the runtime without sending its normal quit command.
        drop(engine);
        let lock = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if let Ok(lock) = repo.acquire_lock() {
                    break lock;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await?;
        let id = repo.snapshot()?.selected.ok_or("no active profile")?;
        repo.rename(&id, "Changed after backup")?;
        let index_path = root.join("profiles.json");
        let backup_path = root.join("profiles.json.bak");
        let backup = std::fs::read(&backup_path)?;
        std::fs::write(&index_path, b"incomplete json")?;
        drop(lock);
        let restarted = start()?;
        tokio::time::timeout(
            Duration::from_secs(5),
            ready(&restarted.handle, |settings| settings.connected),
        )
        .await??;
        let restored = repo.proxy_journal()?.is_none() && read_macos_proxy()? == before;
        let profile_recovered = std::fs::read(index_path)? == backup
            && std::fs::read(backup_path)? == backup
            && restarted.handle.profiles.borrow().selected.as_ref() == Some(&id)
            && restarted
                .handle
                .profiles
                .borrow()
                .profiles
                .first()
                .is_some_and(|p| p.name == "Direct");
        restarted.handle.shutdown().await;
        if !restored {
            return Err("startup did not recover the original system proxy preferences".into());
        }
        if !profile_recovered {
            return Err("startup did not recover the active profile from its index backup".into());
        }
        Ok(())
    }
    .await;
    if let Some(journal) = repo.proxy_journal()? {
        PlatformSystemProxy::default().recover(&journal)?;
        repo.remove_proxy_journal()?;
    }
    result
}

#[cfg(target_os = "macos")]
fn read_macos_proxy() -> Result<String, Box<dyn std::error::Error>> {
    let output = std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .output()?;
    if !output.status.success() {
        return Err("cannot read effective macOS proxy".into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

#[cfg(target_os = "macos")]
fn macos_proxy_enabled(config: &str) -> bool {
    config
        .lines()
        .any(|line| line.contains("Enable") && line.trim_end().ends_with(": 1"))
}

#[cfg(target_os = "macos")]
async fn verify_macos_system_proxy(
    handle: &RuntimeHandle,
    repository: &ProfileRepository,
    url: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    async fn select(handle: &RuntimeHandle, node: &str) -> Result<(), Box<dyn std::error::Error>> {
        let mut proxies = handle.proxies.clone();
        handle.send(AppCommand::SelectProxy {
            group: "Proxy".into(),
            node: node.into(),
        })?;
        tokio::time::timeout(Duration::from_secs(5), async {
            while proxies
                .borrow_and_update()
                .groups
                .iter()
                .find(|g| g.name == "Proxy")
                .is_none_or(|g| g.selected != node)
            {
                proxies.changed().await?;
            }
            Ok::<_, tokio::sync::watch::error::RecvError>(())
        })
        .await??;
        Ok(())
    }

    let original = read_macos_proxy()?;
    if macos_proxy_enabled(&original) {
        return Err("macOS system proxy acceptance requires a host with no enabled proxy".into());
    }
    select(handle, "DIRECT").await?;
    handle.send(AppCommand::SetSystemProxy(true))?;
    ready(handle, |s| !s.busy && (s.system_proxy || s.error.is_some())).await?;
    if let Some(error) = handle.settings.borrow().error.clone() {
        return Err(error.into());
    }
    let journal = repository
        .proxy_journal()?
        .ok_or("Vela did not save proxy ownership before enabling system proxy")?;
    let port = handle.settings.borrow().mixed_port;
    let config = read_macos_proxy()?;
    if !config.contains("HTTPProxy : 127.0.0.1") || !config.contains(&format!("HTTPPort : {port}"))
    {
        return Err("macOS did not apply Vela's proxy endpoint".into());
    }
    let system_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()?;
    if system_client.get(url).send().await?.text().await? != "vela-proxy-ok" {
        return Err("the system proxy client did not forward through DIRECT".into());
    }
    select(handle, "REJECT").await?;
    let blocked = match system_client.get(url).send().await {
        Ok(response) => !response.status().is_success(),
        Err(_) => true,
    };
    if !blocked {
        return Err("the system proxy client bypassed the REJECT policy".into());
    }
    select(handle, "DIRECT").await?;
    let journal: serde_json::Value = serde_json::from_slice(&journal)?;
    let service = journal
        .pointer("/previous/0/service")
        .and_then(serde_json::Value::as_str)
        .ok_or("the journal did not record the primary network service")?;
    handle.send(AppCommand::UpdateDesktop(
        vela_domain::DesktopSetting::SystemProxyGuard(true),
    ))?;
    ready(handle, |s| s.desktop.system_proxy_guard).await?;
    let networksetup = |arguments: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
        let output = std::process::Command::new("/usr/sbin/networksetup")
            .args(arguments)
            .output()?;
        if !output.status.success() {
            return Err("cannot change or read the test HTTP proxy".into());
        }
        Ok(String::from_utf8(output.stdout)?)
    };
    networksetup(&["-setwebproxystate", service, "off"])?;
    if !networksetup(&["-getwebproxy", service])?.contains("Enabled: No") {
        return Err("the test could not observe the disabled HTTP proxy".into());
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if networksetup(&["-getwebproxy", service])?.contains("Enabled: Yes") {
                return Ok::<(), Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await??;
    handle.send(AppCommand::SetSystemProxy(false))?;
    ready(handle, |s| {
        !s.busy && (!s.system_proxy || s.error.is_some())
    })
    .await?;
    if let Some(error) = handle.settings.borrow().error.clone() {
        return Err(error.into());
    }
    if read_macos_proxy()? != original || repository.proxy_journal()?.is_some() {
        return Err("macOS system proxy settings or journal were not restored".into());
    }
    eprintln!(
        "macOS system proxy passed: DIRECT/REJECT forwarding, guard reapplied HTTP proxy, restored off state"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "requires VELA_TEST_CONCORD pointing to a real Concord executable"]
async fn round_trips_profile_and_rule_exports_and_imports_against_real_mihomo()
-> Result<(), Box<dyn std::error::Error>> {
    let executable = test_concord_executable()?;
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("vela");
    let repo = ProfileRepository::open(root.clone())?;
    let id = repo.import(
        "Scripted Rules".into(),
        "builtin".into(),
        DownloadedProfile {
            yaml: DIRECT_PROFILE.into(),
            subscription: None,
        },
    )?;
    repo.persist_edit(&ProfileEdit {
        id: id.clone(),
        document: ProfileDocument::ProfileScript,
        previous: String::new(),
        source: r#"
function main(config) {
    return {
        mode: "rule",
        "allow-lan": false,
        "bind-address": "127.0.0.1",
        "proxy-groups": [
            { name: "ExportGroup", type: "select", proxies: ["DIRECT", "REJECT"] }
        ],
        rules: [
            "DOMAIN,script-host.vela.test,ExportGroup",
            "DOMAIN-SUFFIX,script-suffix.vela.test,DIRECT",
            "IP-CIDR,127.0.0.0/8,DIRECT,no-resolve",
            "IP-CIDR6,::1/128,DIRECT,no-resolve",
            "PROCESS-PATH-REGEX,^/Applications/Vela\\.app/.*,DIRECT",
            "MATCH,DIRECT"
        ]
    };
}
"#
        .into(),
    })?;
    repo.select(&id)?;

    let engine = RuntimeEngine::start_options(RuntimeOptions {
        core_path: Some(executable),
        data_home: Some(root),
        ..Default::default()
    })?;
    let handle = &engine.handle;
    ready(handle, |settings| settings.connected).await?;

    // 1. Export real Mihomo /rules output (which contains PascalCase types) and verify YAML keywords.
    let initial_rules = handle.rules.borrow().rules.clone();
    assert!(
        initial_rules
            .iter()
            .any(|rule| rule.payload == "script-host.vela.test"),
        "expected scripted rules in live Mihomo snapshot"
    );
    let exported_rules_path = directory.path().join("exported-rules.yaml");
    handle
        .export_rules(exported_rules_path.clone(), initial_rules)
        .await?;
    let exported_yaml = tokio::fs::read_to_string(&exported_rules_path).await?;
    assert!(exported_yaml.contains("DOMAIN,script-host.vela.test,ExportGroup"));
    assert!(exported_yaml.contains("DOMAIN-SUFFIX,script-suffix.vela.test,DIRECT"));
    assert!(exported_yaml.contains("IP-CIDR,127.0.0.0/8,DIRECT"));
    assert!(exported_yaml.contains("IP-CIDR6,::1/128,DIRECT"));
    assert!(exported_yaml.contains("PROCESS-PATH-REGEX,"));
    assert!(exported_yaml.contains("MATCH,DIRECT"));

    // 2. Round-trip import the exported rules file back into the scripted profile.
    let count = handle.import_rules(exported_rules_path).await?;
    assert!(count >= 6);

    // 3. Import legacy PascalCase & plain-text rules and verify prepend priority & trailing MATCH.
    let custom_rules_path = directory.path().join("custom-rules.txt");
    tokio::fs::write(
        &custom_rules_path,
        "# Custom rules\nDomain,imported.vela.test,DIRECT\nDomainSuffix,extra.vela.test,REJECT\nMatch,DIRECT\n",
    )
    .await?;
    let imported_count = handle.import_rules(custom_rules_path).await?;
    assert_eq!(imported_count, 3);
    assert_eq!(handle.rules.borrow().imported_count, 3);
    let live_rules = handle.rules.borrow().rules.clone();
    assert_eq!(
        live_rules.first().map(|rule| rule.payload.as_str()),
        Some("imported.vela.test")
    );
    assert!(
        live_rules
            .iter()
            .any(|rule| rule.payload == "extra.vela.test" && rule.policy == "REJECT")
    );
    assert!(
        live_rules
            .last()
            .is_some_and(|rule| rule.kind.eq_ignore_ascii_case("match"))
    );

    // 4. Reject invalid rule referencing a missing policy group, retain live config, and report Mihomo reason cleanly.
    let bad_rules_path = directory.path().join("bad-rules.yaml");
    tokio::fs::write(
        &bad_rules_path,
        "rules:\n  - DOMAIN,broken.vela.test,NoSuchPolicyGroup\n",
    )
    .await?;
    let Err(err) = handle.import_rules(bad_rules_path).await else {
        return Err("Mihomo must reject rules referencing a missing proxy group".into());
    };
    let err = err.to_string();
    assert!(
        !err.contains("invalid configuration: invalid configuration:"),
        "unexpected duplicate error prefix: {err}"
    );
    assert!(
        err.contains("NoSuchPolicyGroup") || err.contains("not found") || err.contains("rejected"),
        "expected informative Mihomo diagnostic, got: {err}"
    );
    assert_eq!(
        handle
            .rules
            .borrow()
            .rules
            .first()
            .map(|rule| rule.payload.as_str()),
        Some("imported.vela.test")
    );

    // 5. Export Profile -> verify full effective rules & policy groups are included, then reimport.
    let exported_profile_path = directory.path().join("exported-profile.yaml");
    handle
        .export_profile(id.clone(), exported_profile_path.clone())
        .await?;
    let imported_text = handle.import_text(exported_profile_path.clone()).await?;
    assert!(imported_text.contains("proxy-groups:"));
    assert!(imported_text.contains("ExportGroup"));
    assert!(imported_text.contains("DOMAIN,imported.vela.test,DIRECT"));
    assert!(imported_text.contains("DOMAIN,script-host.vela.test,ExportGroup"));
    assert!(!imported_text.contains("external-controller-unix"));
    assert!(!imported_text.contains("secret:"));

    let before_profiles = handle.profiles.borrow().profiles.len();
    handle.send(AppCommand::ImportProfile {
        name: "Reimported Profile".into(),
        source: exported_profile_path.to_string_lossy().into_owned(),
    })?;
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut profiles = handle.profiles.clone();
        while profiles.borrow_and_update().profiles.len() == before_profiles {
            profiles.changed().await?;
        }
        Ok::<_, tokio::sync::watch::error::RecvError>(())
    })
    .await??;
    assert!(
        handle
            .profiles
            .borrow()
            .profiles
            .iter()
            .any(|profile| profile.name == "Reimported Profile")
    );

    // 6. Clear imported rules -> imported_count becomes 0, script rules remain active.
    handle.clear_imported_rules().await?;
    assert_eq!(handle.rules.borrow().imported_count, 0);
    assert!(
        !handle
            .rules
            .borrow()
            .rules
            .iter()
            .any(|rule| rule.payload == "imported.vela.test")
    );
    assert!(
        handle
            .rules
            .borrow()
            .rules
            .iter()
            .any(|rule| rule.payload == "script-host.vela.test")
    );

    // 7. Reset profile overrides -> clears both ProfileMerge and ProfileScript and reloads cleanly.
    handle.reset_profile_overrides(id.clone()).await?;
    assert!(
        !handle
            .rules
            .borrow()
            .rules
            .iter()
            .any(|rule| rule.payload == "script-host.vela.test")
    );
    let workspace = handle.open_profile_editor(id).await?;
    assert!(workspace.documents.profile_merge.is_empty());
    assert!(workspace.documents.profile_script.is_empty());

    handle.shutdown().await;
    Ok(())
}
