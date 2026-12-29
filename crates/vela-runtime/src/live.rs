use super::{Aggregator, Publishers, RuntimeCommand, StopSignal, editor, tools};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::mpsc;
use vela_config::{
    DIRECT_PROFILE, DownloadedProfile, ProfileRepository, data_directory, download_profile,
};
use vela_domain::*;
use vela_engine::{ControllerEndpoint, EngineClient, StreamKind, decode_connections};
use vela_platform::{PlatformSystemProxy, ProxyAddress, SystemProxy};
use vela_service::{Sidecar, resolve_core, validate};

pub(crate) mod dashboard_session;
#[cfg(target_os = "macos")]
mod enhanced;

#[derive(Default)]
pub struct RuntimeOptions {
    pub mock: bool,
    pub mock_stress: bool,
    pub dashboard_client: bool,
    pub controller: Option<String>,
    pub secret: Option<String>,
    /// A supplied executable opts into starting an owned sidecar at launch.
    pub core_path: Option<PathBuf>,
    pub alpha: bool,
    /// Tests may inject an isolated directory without changing process environment.
    pub data_home: Option<PathBuf>,
}

pub(super) async fn disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, VelaError> + Send + 'static,
) -> Result<T, VelaError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| VelaError::Io("background storage task failed".into()))?
}

enum Event {
    Frame(StreamKind, Value),
    Offline(StreamKind),
    ClearHistory,
    ClearLogs,
    ClearDnsStream,
    DnsQuery(DnsQueryEvent),
}

struct Live {
    client: EngineClient,
    #[cfg(target_os = "macos")]
    normal_client: EngineClient,
    #[cfg(target_os = "macos")]
    enhanced: Option<vela_service::enhanced::Session>,
    repo: ProfileRepository,
    core: Option<Sidecar>,
    injections: Value,
    proxy: Arc<dyn SystemProxy>,
    settings: SettingsSnapshot,
    proxies: ProxySnapshot,
    last_network_env: Option<NetworkEnvironment>,
    last_ipv6_available: Option<bool>,
    #[cfg(target_os = "macos")]
    last_system_dns: Vec<String>,
    capture: super::capture::CaptureManager,
    plugins: Arc<vela_plugin::PluginRegistry>,
    stability: super::observability::StabilityTracker,
    node_geo: crate::node_geo::NodeGeoTracker,
    tx: Publishers,
    events: mpsc::Sender<Event>,
    sensitive: String,
    controller_secret: String,
    published_dashboard_session: std::sync::Mutex<Option<dashboard_session::DashboardSession>>,
    _data_lock: std::fs::File,
}

struct PreparedEdit {
    target: editor::CompiledProfile,
    running: Option<String>,
    target_is_active: bool,
}

fn prepare_edit(
    repo: &ProfileRepository,
    edit: &ProfileEdit,
    injections: Value,
) -> Result<Result<PreparedEdit, Vec<ProfileDiagnostic>>, VelaError> {
    let mut workspace = repo.editor_workspace(&edit.id)?;
    editor::apply_draft(&mut workspace, edit)?;
    let target = match editor::compile(&workspace, injections.clone()) {
        Ok(compiled) => compiled,
        Err(diagnostics) => return Ok(Err(diagnostics)),
    };
    let selected = repo.snapshot()?.selected;
    let target_is_active = selected.as_deref() == Some(&edit.id);
    let running = if target_is_active {
        Some(target.yaml.clone())
    } else if edit.document.is_global()
        && let Some(selected) = selected
    {
        let mut active = repo.editor_workspace(&selected)?;
        editor::apply_draft(&mut active, edit)?;
        match editor::compile(&active, injections) {
            Ok(compiled) => Some(compiled.yaml),
            Err(mut diagnostics) => {
                for entry in &mut diagnostics {
                    entry.document = None;
                    entry.position = None;
                    entry.message = format!("{}: {}", active.name, entry.message);
                }
                return Ok(Err(diagnostics));
            }
        }
    } else {
        None
    };
    Ok(Ok(PreparedEdit {
        target,
        running,
        target_is_active,
    }))
}

pub(super) async fn run(
    options: RuntimeOptions,
    tx: Publishers,
    mut commands: mpsc::Receiver<RuntimeCommand>,
    mut stop: StopSignal,
) {
    let (events_tx, events) = mpsc::channel(256);
    let auto_update_checks = options.data_home.is_none() && options.controller.is_none();
    let live = initialize(options, tx.clone(), events_tx).await;
    let mut live = match live {
        Ok(live) => live,
        Err(error) => {
            tx.settings.send_replace(Arc::new(SettingsSnapshot {
                error: Some(error.to_string()),
                ..Default::default()
            }));
            drop(commands);
            let _ = stop.requested.changed().await;
            let _ = stop.complete.send(true);
            return;
        }
    };
    let log_secret = std::mem::take(&mut live.sensitive);
    let data_root = live.repo.root().to_path_buf();
    let aggregator = tokio::spawn(aggregate(events, tx.clone(), log_secret, Some(data_root)));
    live.capture.set_upstream_port(live.capture_upstream_port());
    live.capture.sync_startup().await;
    let mut streams = live.start_streams();
    let update_scheduler = if auto_update_checks {
        let updates_root = live.repo.root().join("updates");
        let update_tx = tx.update.clone();
        let settings_rx = tx.settings.subscribe();
        Some(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if matches!(
                update_tx.borrow().as_ref(),
                super::releases::AppUpdateState::Idle
            ) {
                let skipped = settings_rx.borrow().desktop.skipped_update_version.clone();
                super::releases::check_and_prepare(
                    updates_root.clone(),
                    update_tx.clone(),
                    false,
                    skipped,
                )
                .await;
            }
            let mut interval = tokio::time::interval(Duration::from_secs(4 * 60 * 60));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            loop {
                interval.tick().await;
                let skipped = settings_rx.borrow().desktop.skipped_update_version.clone();
                super::releases::check_and_prepare(
                    updates_root.clone(),
                    update_tx.clone(),
                    false,
                    skipped,
                )
                .await;
            }
        }))
    } else {
        None
    };
    let mut maintenance = tokio::time::interval(Duration::from_secs(5));
    maintenance.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = stop.requested.changed() => break,
            command = commands.recv() => {
                let Some(command) = command else { break };
                let command = match command {
                    RuntimeCommand::Action(command) => command,
                    RuntimeCommand::OpenProfile { id, reply } => {
                        let _ = reply.send(live.open_editor(id).await);
                        continue;
                    }
                    RuntimeCommand::SaveProfile { edit, reply } => {
                        live.settings.busy = true;
                        live.publish_settings();
                        let result = live.save_edit(edit).await;
                        live.settings.busy = false;
                        live.publish_settings();
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::ImportVerge { directory, reply } => {
                        live.settings.busy = true;
                        live.publish_settings();
                        let repo = live.repo.clone();
                        let result = disk(move || {
                            let report = repo.import_verge(directory)?;
                            Ok((report, repo.snapshot()?))
                        }).await.map(|(report, snapshot)| {
                            live.tx.profiles.send_replace(Arc::new(snapshot));
                            report
                        });
                        live.settings.busy = false;
                        live.publish_settings();
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::Providers { kind, update, reply } => {
                        let client = live.client.clone();
                        tokio::spawn(async move {
                            let result = async {
                                if let Some(name) = update {
                                    client.refresh_provider(kind, &name).await?;
                                }
                                client.providers(kind).await
                            }.await;
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    RuntimeCommand::PreviewRule { target, reply } => {
                        let client = live.client.clone();
                        tokio::spawn(async move {
                            let result = async {
                                let rules = client.rules().await?;
                                let providers = if rules.rules.iter().any(|rule| rule.kind == "RuleSet" && !rule.disabled) {
                                    client.providers(ProviderKind::Rules).await.unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                                crate::rule_tools::preview(&target, &rules.rules, &providers)
                            }.await;
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    RuntimeCommand::CheckAppUpdate => {
                        let updates_root = live.repo.root().join("updates");
                        let update_tx = live.tx.update.clone();
                        tokio::spawn(async move {
                            super::releases::check_and_prepare(updates_root, update_tx, true, None)
                                .await;
                        });
                        continue;
                    }
                    RuntimeCommand::DownloadAppUpdate { version } => {
                        let updates_root = live.repo.root().join("updates");
                        let update_tx = live.tx.update.clone();
                        tokio::spawn(async move {
                            super::releases::download(updates_root, &version, update_tx).await;
                        });
                        continue;
                    }
                    RuntimeCommand::InstallAppUpdate { version, dashboard_open, reply } => {
                        let updates_root = live.repo.root().join("updates");
                        let update_tx = live.tx.update.clone();
                        let state_path = live.repo.root().join("restart-state.json");
                        let snapshot = capture_restart_state(
                            &live.settings,
                            &live.proxies,
                            dashboard_open,
                        );
                        tokio::spawn(async move {
                            let result = super::releases::install(updates_root, &version, update_tx).await;
                            if result.is_ok()
                                && let Err(error) = save_restart_state(state_path, snapshot).await
                            {
                                tracing::warn!(%error, "could not save restart state before update");
                            }
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    RuntimeCommand::CheckEgress(reply) => {
                        if live.core.is_some()
                            && live.settings.connected
                            && live.settings.mixed_port != 0
                        {
                            let port = live.settings.mixed_port;
                            tokio::spawn(async move {
                                let _ = reply.send(crate::egress::check(port).await);
                            });
                        } else {
                            let _ = reply.send(Err(VelaError::Unavailable(
                                "Connect a Vela-managed core to check its outbound network".into(),
                            )));
                        }
                        continue;
                    }
                    RuntimeCommand::CheckProxyEgress { proxy, reply } => {
                        if live.settings.connected {
                            let client = live.client.clone();
                            tokio::spawn(async move {
                                let _ = reply
                                    .send(crate::egress::check_for_proxy(&client, proxy).await);
                            });
                        } else {
                            let _ = reply.send(Err(VelaError::Unavailable(
                                "Connect a Concord controller to probe a specific proxy".into(),
                            )));
                        }
                        continue;
                    }
                    RuntimeCommand::ProbeEndpoint { target, reply } => {
                        if live.core.is_some()
                            && live.settings.connected
                            && live.settings.mixed_port != 0
                        {
                            let port = live.settings.mixed_port;
                            tokio::spawn(async move {
                                let _ = reply.send(crate::egress::probe_endpoint(port, &target).await);
                            });
                        } else {
                            let _ = reply.send(Err(VelaError::Unavailable(
                                "Connect a Vela-managed core to test endpoints".into(),
                            )));
                        }
                        continue;
                    }
                    RuntimeCommand::AddQuickRule { rule, reply } => {
                        let _ = reply.send(live.add_quick_rule(rule).await);
                        continue;
                    }
                    RuntimeCommand::UpdateCaptureConfig { config, reply } => {
                        live.capture.set_upstream_port(live.capture_upstream_port());
                        let want_takeover = config.enabled && config.takeover_system_proxy;
                        let capture_port = config.listen_port;
                        let result = live.capture.update_config(config).await;
                        if result.is_ok() {
                            live.sync_capture_system_proxy(want_takeover, capture_port).await;
                        }
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::ReplayCapture { exchange, reply } => {
                        live.capture.set_upstream_port(live.capture_upstream_port());
                        let state = live.capture.replay_state();
                        let exchange = *exchange;
                        tokio::spawn(async move {
                            let _ = reply.send(super::capture::replay_exchange(state, exchange).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ComposeCapture { request, reply } => {
                        live.capture.set_upstream_port(live.capture_upstream_port());
                        let state = live.capture.replay_state();
                        let request = *request;
                        tokio::spawn(async move {
                            let _ = reply.send(super::capture::compose_exchange(state, request).await);
                        });
                        continue;
                    }
                    RuntimeCommand::InstallMacCa { reply } => {
                        let cert_path = live.capture.ca_cert_path();
                        tokio::spawn(async move {
                            let _ = reply.send(super::capture::install_mac_root_ca(cert_path).await);
                        });
                        continue;
                    }
                    RuntimeCommand::InstallSimulatorCa { udid, reply } => {
                        let cert_path = live.capture.ca_cert_path();
                        tokio::spawn(async move {
                            let _ = reply.send(
                                super::capture::install_simulator_root_ca(cert_path, udid).await,
                            );
                        });
                        continue;
                    }
                    RuntimeCommand::ListBootedSimulators { reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(super::capture::list_booted_simulators().await);
                        });
                        continue;
                    }
                    RuntimeCommand::ResolveBreakpoint { id, decision, reply } => {
                        let _ = reply.send(live.capture.resolve_breakpoint(id, decision));
                        continue;
                    }
                    RuntimeCommand::ImportHar { path, reply } => {
                        let state = live.capture.replay_state();
                        tokio::spawn(async move {
                            let res = tokio::fs::read_to_string(&path)
                                .await
                                .map_err(|e| VelaError::Io(e.kind().to_string()))
                                .and_then(|raw| vela_domain::import_har(&raw))
                                .map(|items| state.import_exchanges(items));
                            let _ = reply.send(res);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportRuleBundle { path, bundle, reply } => {
                        let content = serde_json::to_string_pretty(&bundle)
                            .unwrap_or_else(|_| "{}".into());
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportRuleBundle { path, reply } => {
                        tokio::spawn(async move {
                            let res = tokio::fs::read_to_string(&path)
                                .await
                                .map_err(|e| VelaError::Io(e.kind().to_string()))
                                .and_then(|raw| {
                                    serde_json::from_str::<vela_domain::CaptureRuleBundle>(&raw)
                                        .map_err(|e| VelaError::Configuration(e.to_string()))
                                });
                            let _ = reply.send(res);
                        });
                        continue;
                    }
                    RuntimeCommand::ClearCaptures => {
                        live.capture.clear();
                        continue;
                    }
                    RuntimeCommand::ClearDnsStream => {
                        let _ = live.events.send(Event::ClearDnsStream).await;
                        continue;
                    }
                    RuntimeCommand::ExportHar { path, exchanges, reply } => {
                        let content = export_har(&exchanges);
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::QueryDns { name, kind, reply } => {
                        let client = live.client.clone();
                        let events = live.events.clone();
                        tokio::spawn(async move {
                            let start = std::time::Instant::now();
                            let result = client.query_dns(&name, kind).await;
                            if let Ok(resp) = &result {
                                let answer = resp
                                    .answers
                                    .first()
                                    .map_or_else(|| "—".into(), |a| a.data.clone());
                                let _ = events
                                    .send(Event::DnsQuery(DnsQueryEvent {
                                        id: 0,
                                        timestamp: String::new(),
                                        domain: name,
                                        record_type: kind.name().into(),
                                        answer,
                                        upstream: "DNS Query".into(),
                                        elapsed_ms: Some(start.elapsed().as_millis() as u64),
                                        cached: false,
                                    }))
                                    .await;
                            }
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    RuntimeCommand::FlushResolver { cache, reply } => {
                        let _ = reply.send(live.client.flush_resolver_cache(cache).await);
                        continue;
                    }
                    RuntimeCommand::ExportLogs { path, snapshot, filter, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_logs(path, snapshot, filter).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportRules { path, rules, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_rules(path, rules).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportProfile { id, path, reply } => {
                        let repo = live.repo.clone();
                        tokio::spawn(async move {
                            let result = async {
                                let content = disk(move || repo.export_effective(&id)).await?;
                                tools::export_text(path, content).await
                            }
                            .await;
                            let _ = reply.send(result);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportText { path, content, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportText { path, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::import_text(path).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportRules { path, reply } => {
                        let _ = reply.send(live.import_rules(path).await);
                        continue;
                    }
                    RuntimeCommand::ClearImportedRules { reply } => {
                        let _ = reply.send(live.clear_imported_rules().await);
                        continue;
                    }
                    RuntimeCommand::ResetProfileOverrides { id, reply } => {
                        let _ = reply.send(live.reset_profile_overrides(id).await);
                        continue;
                    }
                    RuntimeCommand::SetPluginEnabled { id, enabled, reply } => {
                        let res = live.plugins.set_enabled(&id, enabled);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            if id == PLUGIN_ROUTING {
                                if enabled {
                                    live.capture.set_upstream_port(live.settings.mixed_port);
                                } else {
                                    live.capture.set_upstream_port(0);
                                    if live.settings.system_proxy {
                                        let _ = live.restore_system_proxy().await;
                                    }
                                    if live.settings.tun {
                                        let _ = live.execute(AppCommand::SetTun(false)).await;
                                    }
                                }
                            }
                            live.publish_settings();
                            live.capture.refresh_snapshot();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ReloadPlugins { reply } => {
                        live.plugins.reload_all();
                        let snap = live.plugins.snapshot();
                        live.settings.plugins = snap.clone();
                        live.publish_settings();
                        live.capture.refresh_snapshot();
                        let _ = reply.send(snap);
                        continue;
                    }
                    RuntimeCommand::SaveProtobufYaml { raw_yaml, reply } => {
                        let res = live.plugins.save_protobuf_yaml(&raw_yaml);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::SaveProtobufConfig { config, reply } => {
                        let res = live.plugins.save_protobuf_config(config);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ApplyRulePackYaml {
                        raw_yaml,
                        ephemeral,
                        ttl_secs,
                        reply,
                    } => {
                        let res = live.plugins.rules.apply_yaml(&raw_yaml, ephemeral, ttl_secs);
                        live.capture.refresh_snapshot();
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::SetRulePackEnabled {
                        name,
                        enabled,
                        reply,
                    } => {
                        let res = live.plugins.rules.set_pack_enabled(&name, enabled);
                        live.capture.refresh_snapshot();
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::RemoveRulePack { name, reply } => {
                        let res = live.plugins.rules.remove_pack(&name);
                        live.capture.refresh_snapshot();
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ClearEphemeralRulePacks { reply } => {
                        let count = live.plugins.rules.clear_ephemeral();
                        live.capture.refresh_snapshot();
                        let _ = reply.send(count);
                        continue;
                    }
                    RuntimeCommand::TestRulePackYaml {
                        raw_yaml,
                        input,
                        reply,
                    } => {
                        let res = live.plugins.test_rule_yaml(&raw_yaml, &input);
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ReloadRulePacks { reply } => {
                        let res = live.plugins.rules.reload_from_disk();
                        live.capture.refresh_snapshot();
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::InstallExternalPlugin {
                        path,
                        symlink,
                        reply,
                    } => {
                        let res = live.plugins.install_external_plugin(&path, symlink);
                        if let Ok((_, snap)) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::RemoveExternalPlugin { id, reply } => {
                        let res = live.plugins.remove_external_plugin(&id);
                        if let Ok((_, snap)) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::TestExternalPlugin {
                        id,
                        method,
                        params,
                        reply,
                    } => {
                        let res = live.plugins.test_external_plugin(&id, &method, params);
                        live.settings.plugins = live.plugins.snapshot();
                        live.publish_settings();
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufAddDir { dir, reply } => {
                        let res = live.plugins.protobuf_add_dir(dir);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufRemoveDir { dir, reply } => {
                        let res = live.plugins.protobuf_remove_dir(&dir);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufAddMapping { mapping, reply } => {
                        let res = live.plugins.protobuf_add_mapping(mapping);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufRemoveMapping { id, reply } => {
                        let res = live.plugins.protobuf_remove_mapping(&id);
                        if let Ok(snap) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufDecodeSample {
                        message_type,
                        raw,
                        reply,
                    } => {
                        let res = live
                            .plugins
                            .protobuf_decode_sample(message_type.as_deref(), &raw)
                            .map(|decoded| {
                                serde_json::json!({
                                    "protocol": decoded.protocol,
                                    "message_type": decoded.message_type,
                                    "grpc_framed": decoded.grpc_framed,
                                    "grpc_compressed": decoded.grpc_compressed,
                                    "schema_resolved": decoded.schema_resolved,
                                    "json": decoded.json,
                                    "pretty_text": decoded.pretty_text,
                                })
                            });
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::InvokeGrpcClient { req, reply } => {
                        let state = live.capture.replay_state();
                        tokio::spawn(async move {
                            let res = super::capture::invoke_grpc_client(state, req).await;
                            let _ = reply.send(res);
                        });
                        continue;
                    }
                    RuntimeCommand::ListGrpcMethods { reply } => {
                        let _ = reply.send(live.plugins.list_grpc_methods());
                        continue;
                    }
                    RuntimeCommand::ExportSession {
                        path,
                        exchanges,
                        reply,
                    } => {
                        let content = export_session(&exchanges);
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportSession { path, reply } => {
                        let state = live.capture.replay_state();
                        tokio::spawn(async move {
                            let res = tokio::fs::read_to_string(&path)
                                .await
                                .map_err(|e| VelaError::Io(e.kind().to_string()))
                                .and_then(|raw| vela_domain::import_session(&raw))
                                .map(|items| state.import_exchanges(items));
                            let _ = reply.send(res);
                        });
                        continue;
                    }
                    RuntimeCommand::InstallOfficialPlugin { name, reply } => {
                        let res = live.plugins.install_official_plugin(&name);
                        if let Ok((_, snap)) = &res {
                            live.settings.plugins = snap.clone();
                            live.publish_settings();
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                };
                if let AppCommand::DismissError = command {
                    if live.settings.error.take().is_some() {
                        live.publish_settings();
                    }
                    continue;
                }
                if let AppCommand::RememberDashboard(placement) = command {
                    if let Err(error) = live.remember_dashboard(placement).await {
                        tracing::warn!(%error, "dashboard placement could not be saved");
                    }
                    continue;
                }
                if let AppCommand::UpdateDesktop(setting) = command {
                    if let Err(error) = live.update_desktop(setting).await {
                        live.settings.error = Some(error.to_string());
                    }
                    live.publish_settings();
                    continue;
                }
                live.settings.busy = true; live.publish_settings();
                let endpoint = live.client.endpoint.clone();
                let result = live.execute(command).await;
                if live.client.endpoint != endpoint {
                    for task in streams { task.abort(); }
                    streams = live.start_streams();
                }
                live.settings.busy = false;
                live.settings.error = result.err().map(|e| e.to_string());
                live.poll_network_environment().await;
                live.publish_settings();
                live.trigger_node_geo_probe();
            }
            _ = maintenance.tick() => {
                if live.settings.login_item != LoginItemStatus::Unavailable
                    && let Ok(status) = disk(|| Ok(vela_platform::login_item_status())).await
                {
                    live.settings.login_item = status;
                }
                if let Some(core) = &mut live.core && let Err(error) = core.supervise().await {
                    live.settings.error = Some(error.to_string());
                }
                live.trigger_node_geo_probe();
                if live.refresh().await.is_err() {
                    live.settings.connected = false;
                    // Never leave our system proxy pointing at an unavailable core.
                    if live.settings.system_proxy
                        && let Err(error) = live.restore_system_proxy().await
                    {
                        live.settings.error = Some(error.to_string());
                    }
                } else if live.settings.system_proxy && live.settings.desktop.system_proxy_guard {
                    let repo = live.repo.clone();
                    let proxy = live.proxy.clone();
                    let result = disk(move || proxy.reconcile(&|data| repo.save_proxy_journal(data))).await;
                    if let Err(error) = &result && !live.settings.proxy_guard_paused {
                        tracing::warn!(%error, "system proxy guard paused");
                    }
                    live.settings.proxy_guard_paused = result.is_err();
                }
                live.poll_network_environment().await;
                live.publish_settings();
            }
        }
    }
    let mut pending_placement = None;
    let mut desktop = live.settings.desktop.clone();
    while let Ok(command) = commands.try_recv() {
        match command {
            RuntimeCommand::Action(AppCommand::RememberDashboard(placement)) => {
                pending_placement = Some(placement);
            }
            RuntimeCommand::Action(AppCommand::UpdateDesktop(setting)) => desktop.set(setting),
            _ => {}
        }
    }
    if let Some(placement) = pending_placement
        && let Err(error) = live.remember_dashboard(placement).await
    {
        tracing::warn!(%error, "dashboard placement could not be saved at shutdown");
    }
    if desktop != live.settings.desktop {
        let repo = live.repo.clone();
        if let Err(error) = disk(move || repo.save_desktop_preferences(desktop)).await {
            tracing::warn!(%error, "desktop settings could not be saved at shutdown");
        }
    }
    if let Some(scheduler) = update_scheduler {
        scheduler.abort();
    }
    for task in streams {
        task.abort();
    }
    aggregator.abort();
    if let Err(error) = live.restore_system_proxy().await {
        tracing::error!(%error, "system proxy restoration failed");
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = live.stop_enhanced().await {
        tracing::error!(%error, "privileged core stop failed");
    }
    if let Some(core) = &mut live.core
        && let Err(error) = core.stop().await
    {
        tracing::error!(%error, "sidecar stop failed");
    }
    let root = live.repo.root().to_path_buf();
    let pid = std::process::id();
    let _ = disk(move || {
        dashboard_session::clear_session_sync(&root, pid);
        Ok(())
    })
    .await;
    let _ = stop.complete.send(true);
}

async fn initialize(
    options: RuntimeOptions,
    tx: Publishers,
    events: mpsc::Sender<Event>,
) -> Result<Live, VelaError> {
    let repo = disk(move || {
        let root = options.data_home.map_or_else(data_directory, Ok)?;
        ProfileRepository::open(root)
    })
    .await?;
    let r = repo.clone();
    let proxy = Arc::new(PlatformSystemProxy::default());
    let recovery = proxy.clone();
    let (
        snapshot,
        secret,
        data_lock,
        dashboard,
        desktop,
        proxy_bypass,
        network_automation,
        network_env,
        login_item,
        core_preference,
        recovery_error,
    ) = disk(move || {
        let lock = r.acquire_lock()?;
        let recovery_error = restore_proxy(recovery.as_ref(), &r).err();
        if let Some(error) = &recovery_error {
            tracing::warn!(%error, "could not recover system proxy settings on startup");
        }
        if r.recover_index()? {
            tracing::warn!("restored the profile index from its backup");
        }
        if r.snapshot()?.profiles.is_empty() {
            let id = r.import(
                "Direct".into(),
                "builtin".into(),
                DownloadedProfile {
                    yaml: DIRECT_PROFILE.into(),
                    subscription: None,
                },
            )?;
            r.select(&id)?;
        }
        Ok((
            r.snapshot()?,
            r.controller_secret()?,
            lock,
            r.dashboard_placement(),
            r.desktop_preferences(),
            r.proxy_bypass_settings(),
            r.network_automation(),
            vela_platform::network_environment(),
            vela_platform::login_item_status(),
            r.core_preference(),
            recovery_error,
        ))
    })
    .await?;
    #[cfg(target_os = "macos")]
    enhanced::recover(repo.root()).await?;
    tx.profiles.send_replace(Arc::new(snapshot));
    let explicit_core = options.core_path.is_some();
    let route_modules = disk({
        let repo = repo.clone();
        move || Ok(repo.route_modules())
    })
    .await?;
    let (endpoint, injections, core) = if let Some(controller) = options.controller {
        (ControllerEndpoint::parse(&controller)?, json!({}), None)
    } else {
        let executable = options
            .core_path
            .unwrap_or_else(|| configured_core(&repo, &core_preference));
        let controller_addr = disk(|| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|error| VelaError::Io(error.kind().to_string()))?;
            let addr = listener
                .local_addr()
                .map_err(|error| VelaError::Io(error.kind().to_string()))?;
            Ok(addr.to_string())
        })
        .await?;
        let endpoint = ControllerEndpoint::parse(&format!("http://{controller_addr}"))?;
        let injections = json!({
            "external-controller": controller_addr,
            "external-controller-tls": "",
            "external-controller-unix": "",
            "external-controller-pipe": "",
            "secret": secret,
            "tun": {"enable": false},
            "allow-lan": false,
            "port": 0,
            "socks-port": 0,
            "redir-port": 0,
            "tproxy-port": 0
        });
        (
            endpoint,
            injections,
            Some(Sidecar::new(
                executable,
                repo.root().into(),
                repo.root().join("runtime-config.yaml"),
            )),
        )
    };
    let auto_start = core
        .as_ref()
        .is_some_and(|core| core.executable().is_file())
        || explicit_core;
    let controller_secret = if core.is_some() {
        Some(secret.as_str())
    } else {
        options.secret.as_deref()
    };
    let client = EngineClient::new(endpoint, controller_secret)?;
    let managed_core = core.is_some();
    #[cfg(target_os = "macos")]
    let (managed_tun_available, enhanced_service) = if managed_core {
        let avail = disk(|| Ok(vela_service::enhanced::available())).await?;
        let core_path = core.as_ref().map(|core| core.executable().to_path_buf());
        let info = vela_service::enhanced::inspect(core_path).await;
        (avail, info)
    } else {
        (false, EnhancedServiceInfo::default())
    };
    let plugins = Arc::new(vela_plugin::PluginRegistry::new(repo.root().to_path_buf()));
    let plugins_snapshot = plugins.snapshot();
    let capture =
        super::capture::CaptureManager::new(repo.root(), tx.capture.clone(), plugins.clone());
    let stability = super::observability::StabilityTracker::new(tx.stability.clone());
    let node_geo =
        crate::node_geo::NodeGeoTracker::load(repo.root().to_path_buf(), tx.node_geo.clone());
    let initial_ipv6 = disk(|| Ok(vela_platform::has_ipv6_connectivity()))
        .await
        .ok();
    let mut live = Live {
        #[cfg(target_os = "macos")]
        normal_client: client.clone(),
        client,
        #[cfg(target_os = "macos")]
        enhanced: None,
        repo,
        core,
        injections,
        capture,
        plugins,
        stability,
        node_geo,
        tx,
        events,
        sensitive: controller_secret.unwrap_or_default().to_string(),
        controller_secret: controller_secret.unwrap_or_default().to_string(),
        published_dashboard_session: std::sync::Mutex::new(None),
        _data_lock: data_lock,
        proxy,
        last_network_env: None,
        last_ipv6_available: initial_ipv6,
        #[cfg(target_os = "macos")]
        last_system_dns: disk(|| Ok(vela_platform::system_dns_servers()))
            .await
            .unwrap_or_default(),
        settings: SettingsSnapshot {
            dashboard,
            desktop,
            proxy_bypass,
            #[cfg(target_os = "macos")]
            enhanced_service,
            network_env,
            plugins: plugins_snapshot,
            route_modules,
            network_automation,
            login_item,
            core_preference,
            managed_core,
            #[cfg(target_os = "macos")]
            managed_tun_available,
            error: recovery_error.map(|error| error.to_string()),
            ..Default::default()
        },
        proxies: ProxySnapshot::default(),
    };
    live.publish_settings();
    if auto_start && live.plugins.is_enabled(PLUGIN_ROUTING) {
        live.settings.busy = true;
        live.publish_settings();
        let mut restored = false;
        if let Err(error) = live.start_core().await {
            tracing::warn!(%error, "managed core startup failed");
            live.settings.error = Some(error.to_string());
        } else {
            restored = live.restore_restart_state().await;
        }
        live.settings.busy = false;
        if !restored {
            live.apply_network_automation_if_matched().await;
        }
        live.publish_settings();
    }
    Ok(live)
}

struct RestartState {
    system_proxy: bool,
    tun: bool,
    mode: OutboundMode,
    selectors: Vec<(String, String)>,
    dashboard_open: bool,
}

fn capture_restart_state(
    settings: &SettingsSnapshot,
    proxies: &ProxySnapshot,
    dashboard_open: bool,
) -> RestartState {
    let selectors = proxies
        .groups
        .iter()
        .filter(|group| group.kind == "Selector" && !group.selected.is_empty())
        .map(|group| (group.name.clone(), group.selected.clone()))
        .collect();
    RestartState {
        system_proxy: settings.system_proxy,
        tun: settings.tun,
        mode: settings.mode,
        selectors,
        dashboard_open,
    }
}

async fn save_restart_state(path: PathBuf, state: RestartState) -> Result<(), VelaError> {
    let mode = match state.mode {
        OutboundMode::Direct => "direct",
        OutboundMode::Rule => "rule",
        OutboundMode::Global => "global",
    };
    let selectors: Vec<Value> = state
        .selectors
        .into_iter()
        .map(|(group, node)| json!({ "group": group, "node": node }))
        .collect();
    let payload = json!({
        "system_proxy": state.system_proxy,
        "tun": state.tun,
        "mode": mode,
        "selectors": selectors,
        "dashboard_open": state.dashboard_open,
    })
    .to_string();
    disk(move || {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, payload.as_bytes())
            .map_err(|e| VelaError::Io(e.kind().to_string()))?;
        std::fs::rename(&tmp, &path).map_err(|e| VelaError::Io(e.kind().to_string()))?;
        Ok(())
    })
    .await
}

fn parse_restart_state(raw: &str) -> Option<RestartState> {
    let json: Value = serde_json::from_str(raw).ok()?;
    let mode = match json.get("mode").and_then(Value::as_str)? {
        "direct" => OutboundMode::Direct,
        "global" => OutboundMode::Global,
        _ => OutboundMode::Rule,
    };
    let selectors = json
        .get("selectors")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let group = item.get("group")?.as_str()?.to_owned();
                    let node = item.get("node")?.as_str()?.to_owned();
                    Some((group, node))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(RestartState {
        system_proxy: json
            .get("system_proxy")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        tun: json.get("tun").and_then(Value::as_bool).unwrap_or(false),
        mode,
        selectors,
        dashboard_open: json
            .get("dashboard_open")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

impl Live {
    async fn restore_restart_state(&mut self) -> bool {
        let path = self.repo.root().join("restart-state.json");
        let raw = disk(move || match std::fs::read_to_string(&path) {
            Ok(content) => {
                let _ = std::fs::remove_file(&path);
                Ok(Some(content))
            }
            Err(_) => Ok(None),
        })
        .await
        .ok()
        .flatten();
        let Some(state) = raw.as_deref().and_then(parse_restart_state) else {
            return false;
        };
        if state.dashboard_open {
            self.tx.reopen_dashboard.send_replace(true);
        }
        let tun_supported = self.settings.connected
            && (!self.settings.managed_core || self.settings.managed_tun_available);
        if state.tun && tun_supported {
            #[cfg(target_os = "macos")]
            let tun_result = if self.core.is_some() {
                self.set_enhanced(true).await
            } else {
                self.client.set_tun(true).await
            };
            #[cfg(not(target_os = "macos"))]
            let tun_result = self.client.set_tun(true).await;
            if let Err(error) = tun_result {
                tracing::warn!(%error, "could not restore TUN Mode after update");
            }
        }
        if self.settings.mode != state.mode
            && let Err(error) = self.client.set_mode(state.mode).await
        {
            tracing::warn!(%error, "could not restore outbound mode after update");
        }
        if !state.selectors.is_empty() {
            let _ = self.refresh().await;
            for (group, node) in &state.selectors {
                let valid = self.proxies.groups.iter().any(|current| {
                    current.name == *group
                        && current.kind == "Selector"
                        && current.selected != *node
                        && current
                            .nodes
                            .iter()
                            .any(|candidate| candidate.name == *node)
                });
                if valid && let Err(error) = self.client.select_proxy(group, node).await {
                    tracing::warn!(%error, %group, %node, "could not restore proxy selection after update");
                }
            }
        }
        if state.system_proxy
            && let Err(error) = self.enable_system_proxy().await
        {
            tracing::warn!(%error, "could not restore System Proxy after update");
        }
        let _ = self.refresh().await;
        true
    }

    fn start_streams(&self) -> Vec<tokio::task::JoinHandle<()>> {
        StreamKind::ALL
            .into_iter()
            .map(|kind| tokio::spawn(feed(self.client.clone(), kind, self.events.clone())))
            .collect()
    }

    async fn restore_system_proxy(&mut self) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let proxy = self.proxy.clone();
        disk(move || restore_proxy(proxy.as_ref(), &repo)).await?;
        self.settings.system_proxy = false;
        self.settings.proxy_guard_paused = false;
        Ok(())
    }

    async fn sync_capture_system_proxy(&mut self, takeover: bool, capture_port: u16) {
        if takeover && capture_port != 0 {
            let address = ProxyAddress {
                host: "127.0.0.1".into(),
                port: capture_port,
                bypass: self.settings.proxy_bypass.effective_domains(),
            };
            let proxy = self.proxy.clone();
            let repo = self.repo.clone();
            let _ =
                disk(move || proxy.enable(&address, &|data| repo.save_proxy_journal(data))).await;
        } else if self.settings.system_proxy && self.settings.mixed_port != 0 {
            let address = ProxyAddress {
                host: "127.0.0.1".into(),
                port: self.settings.mixed_port,
                bypass: self.settings.proxy_bypass.effective_domains(),
            };
            let proxy = self.proxy.clone();
            let repo = self.repo.clone();
            let _ =
                disk(move || proxy.enable(&address, &|data| repo.save_proxy_journal(data))).await;
        } else {
            let _ = self.restore_system_proxy().await;
        }
    }

    async fn enable_system_proxy(&mut self) -> Result<(), VelaError> {
        if !self.client.endpoint.is_local()
            || !self.settings.connected
            || self.settings.mixed_port == 0
        {
            return Err(VelaError::Unavailable(
                "system proxy requires a connected local mixed-port controller".into(),
            ));
        }
        if !self.settings.system_proxy {
            self.restore_system_proxy().await?;
            let address = ProxyAddress {
                host: "127.0.0.1".into(),
                port: self.settings.mixed_port,
                bypass: self.settings.proxy_bypass.effective_domains(),
            };
            let proxy = self.proxy.clone();
            let repo = self.repo.clone();
            disk(move || proxy.enable(&address, &|data| repo.save_proxy_journal(data))).await?;
            self.settings.system_proxy = true;
        }
        Ok(())
    }

    async fn persist_core_preference(
        &mut self,
        preference: CorePreference,
    ) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let saved = preference.clone();
        disk(move || repo.save_core_preference(&saved)).await?;
        self.settings.core_preference = preference;
        Ok(())
    }

    async fn reset_bundled_core(&mut self) -> Result<(), VelaError> {
        let mut preference = self.settings.core_preference.clone();
        preference.custom = None;
        self.switch_core(preference).await
    }

    async fn use_custom_core(&mut self, path: PathBuf) -> Result<(), VelaError> {
        let path = disk(move || {
            std::fs::canonicalize(path)
                .map_err(|_| VelaError::Unavailable("Custom core path is unavailable".into()))
        })
        .await?;
        let mut preference = self.settings.core_preference.clone();
        preference.custom = Some(path);
        self.switch_core(preference).await
    }

    async fn switch_core(&mut self, preference: CorePreference) -> Result<(), VelaError> {
        #[cfg(target_os = "macos")]
        if self.enhanced.is_some() {
            return Err(VelaError::Unavailable(
                "Turn off TUN Mode before changing the Concord core".into(),
            ));
        }
        let previous = self.core.as_ref().ok_or_else(|| {
            VelaError::Unavailable("External controllers manage their own core".into())
        })?;
        let executable = configured_core(&self.repo, &preference);
        if executable == previous.executable() && self.settings.connected {
            return self.persist_core_preference(preference).await;
        }
        let _ = vela_service::core_version(&executable).await?;
        let repo = self.repo.clone();
        let injections = self.injections.clone();
        let candidate = disk(move || {
            let id = repo
                .snapshot()?
                .selected
                .ok_or_else(|| VelaError::Configuration("select a profile first".into()))?;
            let payload = repo.effective(&id, injections)?;
            repo.write_candidate(&payload)
        })
        .await?;
        let warnings = validate(&executable, &candidate).await?;
        self.settings.core_warnings = warnings;
        let proxy_was_enabled = self.settings.system_proxy;
        let core_was_connected = self.settings.connected;
        let mode = self.settings.mode;
        if proxy_was_enabled {
            self.restore_system_proxy().await?;
        }
        let mut previous = self.core.take().ok_or_else(|| {
            VelaError::Unavailable("External controllers manage their own core".into())
        })?;
        if let Err(error) = previous.stop().await {
            self.core = Some(previous);
            return Err(error);
        }
        self.settings.connected = false;
        self.core = Some(Sidecar::new(
            executable,
            self.repo.root().into(),
            self.repo.root().join("runtime-config.yaml"),
        ));
        let applied = async {
            self.start_core().await?;
            self.client.set_mode(mode).await?;
            self.settings.mode = mode;
            self.persist_core_preference(preference).await
        }
        .await;
        if let Err(error) = applied {
            if let Some(core) = &mut self.core {
                let _ = core.stop().await;
            }
            self.core = Some(previous);
            self.settings.connected = false;
            if core_was_connected {
                self.start_core().await?;
                self.client.set_mode(mode).await?;
                self.settings.mode = mode;
                if proxy_was_enabled {
                    self.enable_system_proxy().await?;
                }
            }
            return Err(error);
        }
        if proxy_was_enabled {
            self.enable_system_proxy().await?;
        }
        Ok(())
    }

    async fn open_editor(&self, id: String) -> Result<ProfileWorkspace, VelaError> {
        let repo = self.repo.clone();
        let injections = self.injections.clone();
        disk(move || {
            Ok(editor::populate_preview(
                repo.editor_workspace(&id)?,
                injections,
            ))
        })
        .await
    }

    async fn import_rules(&mut self, path: PathBuf) -> Result<usize, VelaError> {
        let imported = tools::import_rules_file(path).await?;
        let count = imported.len();
        let repo = self.repo.clone();
        let (id, existing_merge) = disk(move || {
            let snapshot = repo.snapshot()?;
            let id = snapshot
                .selected
                .ok_or_else(|| VelaError::Configuration("Select an active profile first".into()))?;
            let workspace = repo.editor_workspace(&id)?;
            Ok((id, workspace.documents.profile_merge))
        })
        .await?;
        let source = tools::replace_imported_rules(&existing_merge, &imported)?;
        let saved = self
            .save_edit(ProfileEdit {
                id,
                document: ProfileDocument::ProfileMerge,
                previous: existing_merge,
                source,
            })
            .await?;
        if saved.effective.is_none() {
            let message = saved
                .diagnostics
                .into_iter()
                .find(|entry| entry.level == DiagnosticLevel::Error)
                .map(|entry| {
                    entry
                        .message
                        .strip_prefix("invalid configuration: ")
                        .unwrap_or(&entry.message)
                        .to_owned()
                })
                .unwrap_or_else(|| "Imported rules were rejected by Concord".into());
            return Err(VelaError::Configuration(message));
        }
        Ok(count)
    }

    async fn add_quick_rule(&mut self, rule: String) -> Result<usize, VelaError> {
        let repo = self.repo.clone();
        let (id, existing_merge) = disk(move || {
            let snapshot = repo.snapshot()?;
            let id = snapshot
                .selected
                .ok_or_else(|| VelaError::Configuration("Select an active profile first".into()))?;
            let workspace = repo.editor_workspace(&id)?;
            Ok((id, workspace.documents.profile_merge))
        })
        .await?;
        let (source, count) = tools::prepend_quick_rule(&existing_merge, &rule)?;
        let saved = self
            .save_edit(ProfileEdit {
                id,
                document: ProfileDocument::ProfileMerge,
                previous: existing_merge,
                source,
            })
            .await?;
        if saved.effective.is_none() {
            let message = saved
                .diagnostics
                .into_iter()
                .find(|entry| entry.level == DiagnosticLevel::Error)
                .map(|entry| {
                    entry
                        .message
                        .strip_prefix("invalid configuration: ")
                        .unwrap_or(&entry.message)
                        .to_owned()
                })
                .unwrap_or_else(|| "Rule was rejected by Concord".into());
            return Err(VelaError::Configuration(message));
        }
        Ok(count)
    }

    async fn clear_imported_rules(&mut self) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let (id, existing_merge) = disk(move || {
            let snapshot = repo.snapshot()?;
            let id = snapshot
                .selected
                .ok_or_else(|| VelaError::Configuration("Select an active profile first".into()))?;
            let workspace = repo.editor_workspace(&id)?;
            Ok((id, workspace.documents.profile_merge))
        })
        .await?;
        let source = tools::clear_imported_rules(&existing_merge)?;
        if source == existing_merge {
            return Ok(());
        }
        let saved = self
            .save_edit(ProfileEdit {
                id,
                document: ProfileDocument::ProfileMerge,
                previous: existing_merge,
                source,
            })
            .await?;
        if saved.effective.is_none() {
            let message = saved
                .diagnostics
                .into_iter()
                .find(|entry| entry.level == DiagnosticLevel::Error)
                .map(|entry| {
                    entry
                        .message
                        .strip_prefix("invalid configuration: ")
                        .unwrap_or(&entry.message)
                        .to_owned()
                })
                .unwrap_or_else(|| "Concord rejected clearing imported rules".into());
            return Err(VelaError::Configuration(message));
        }
        Ok(())
    }

    async fn reset_profile_overrides(&mut self, id: String) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let injections = self.injections.clone();
        let target_id = id.clone();
        let (is_active, payload) = disk(move || {
            let snapshot = repo.snapshot()?;
            let is_active = snapshot.selected.as_deref() == Some(target_id.as_str());
            let payload = repo.effective_without_profile_overrides(&target_id, injections)?;
            Ok((is_active, payload))
        })
        .await?;
        let mut previous_runtime = None;
        if is_active {
            if self.core.is_none() && !self.settings.connected {
                return Err(VelaError::Unavailable("controller is not connected".into()));
            }
            previous_runtime = self.apply_payload(&payload).await?;
        } else if let Some(core) = &self.core {
            let repo = self.repo.clone();
            let candidate_payload = payload.clone();
            let candidate = disk(move || repo.write_candidate(&candidate_payload)).await?;
            let _ = validate(core.executable(), &candidate).await?;
        }
        let repo = self.repo.clone();
        if let Err(error) = disk(move || repo.reset_profile_overrides(&id)).await {
            if is_active {
                self.restore_payload(previous_runtime.as_deref(), true)
                    .await?;
            }
            return Err(error);
        }
        if is_active && self.settings.connected {
            let _ = self.refresh().await;
        }
        Ok(())
    }

    async fn save_edit(&mut self, edit: ProfileEdit) -> Result<ProfileSave, VelaError> {
        let repo = self.repo.clone();
        let injections = self.injections.clone();
        let (edit, prepared) = disk(move || {
            let prepared = prepare_edit(&repo, &edit, injections)?;
            Ok((edit, prepared))
        })
        .await?;
        let PreparedEdit {
            target,
            running,
            target_is_active,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(diagnostics) => return Ok(editor::rejected(diagnostics)),
        };
        let mut diagnostics = target.diagnostics;
        if !target_is_active && let Some(core) = &self.core {
            let repo = self.repo.clone();
            let candidate = disk(move || repo.write_candidate(&target.yaml)).await?;
            if let Err(error) = validate(core.executable(), &candidate).await {
                diagnostics.push(editor::error_entry(error));
                return Ok(editor::rejected(diagnostics));
            }
        }
        let mut previous_runtime = None;
        if let Some(payload) = &running {
            if self.core.is_none() && !self.settings.connected {
                return Err(VelaError::Unavailable("controller is not connected".into()));
            }
            match self.apply_payload(payload).await {
                Ok(old) => previous_runtime = old,
                Err(error) => {
                    diagnostics.push(editor::error_entry(error));
                    return Ok(editor::rejected(diagnostics));
                }
            }
        }
        let repo = self.repo.clone();
        if let Err(error) = disk(move || repo.persist_edit(&edit)).await {
            if running.is_some() {
                self.restore_payload(previous_runtime.as_deref(), true)
                    .await?;
            }
            return Err(error);
        }
        let reloaded = running.is_some() && self.settings.connected;
        if reloaded && let Err(error) = self.refresh().await {
            diagnostics.push(ProfileDiagnostic {
                document: None,
                level: DiagnosticLevel::Warning,
                position: None,
                message: format!("Controller status refresh: {error}"),
            });
        }
        Ok(ProfileSave {
            effective: Some(target.preview),
            effective_hosts: Some(target.hosts),
            diagnostics,
            validated_by_core: self.core.is_some(),
            reloaded,
        })
    }

    async fn remember_dashboard(&mut self, placement: DashboardPlacement) -> Result<(), VelaError> {
        let placement = placement.normalized();
        if self.settings.dashboard.as_ref() == Some(&placement) {
            return Ok(());
        }
        let to_write = placement.clone();
        let repo = self.repo.clone();
        disk(move || repo.remember_dashboard(to_write)).await?;
        self.settings.dashboard = Some(placement);
        self.publish_settings();
        Ok(())
    }
    async fn update_desktop(&mut self, setting: DesktopSetting) -> Result<(), VelaError> {
        let mut desktop = self.settings.desktop.clone();
        desktop.set(setting);
        if desktop != self.settings.desktop {
            let to_save = desktop.clone();
            let repo = self.repo.clone();
            disk(move || repo.save_desktop_preferences(to_save)).await?;
            self.settings.desktop = desktop;
            if !self.settings.desktop.system_proxy_guard {
                self.settings.proxy_guard_paused = false;
            }
        }
        Ok(())
    }

    async fn update_proxy_bypass(&mut self, bypass: ProxyBypassSettings) -> Result<(), VelaError> {
        if bypass != self.settings.proxy_bypass {
            let repo = self.repo.clone();
            let to_save = bypass.clone();
            disk(move || repo.save_proxy_bypass_settings(&to_save)).await?;
            self.settings.proxy_bypass = bypass;
            if self.settings.system_proxy {
                let effective = self.settings.proxy_bypass.effective_domains();
                let proxy = self.proxy.clone();
                let repo = self.repo.clone();
                disk(move || {
                    proxy.update_bypass(&effective, &|data| repo.save_proxy_journal(data))
                })
                .await?;
            }
        }
        Ok(())
    }

    async fn update_network_automation(
        &mut self,
        automation: NetworkAutomationSettings,
    ) -> Result<(), VelaError> {
        if automation != self.settings.network_automation {
            let repo = self.repo.clone();
            let to_save = automation.clone();
            disk(move || repo.save_network_automation(&to_save)).await?;
            self.settings.network_automation = automation;
            if !self.settings.network_automation.enabled {
                self.settings.active_automation_rule = None;
            } else {
                self.apply_network_automation_if_matched().await;
            }
        }
        Ok(())
    }

    async fn poll_network_environment(&mut self) {
        let Ok(env) = disk(|| Ok(vela_platform::network_environment())).await else {
            return;
        };
        let changed = self.last_network_env.as_ref() != Some(&env);
        self.settings.network_env = env.clone();
        if changed {
            self.last_network_env = Some(env);
            self.apply_network_automation_if_matched().await;
            self.realign_ipv6_if_changed().await;
        }
        #[cfg(target_os = "macos")]
        self.realign_tun_system_dns_if_changed().await;
    }

    #[cfg(target_os = "macos")]
    async fn realign_tun_system_dns_if_changed(&mut self) {
        if self.enhanced.is_none() || !self.settings.connected {
            return;
        }
        let Ok(dns) = disk(|| Ok(vela_platform::system_dns_servers())).await else {
            return;
        };
        if dns.is_empty() || dns == self.last_system_dns {
            return;
        }
        self.last_system_dns = dns;
        let repo = self.repo.clone();
        let Ok(Some(payload)) = disk(move || repo.runtime_payload()).await else {
            return;
        };
        if payload.contains("system")
            && let Err(error) = self.reload_payload(&payload).await
        {
            tracing::warn!(%error, "could not refresh TUN system DNS after network change");
        }
    }

    async fn realign_ipv6_if_changed(&mut self) {
        let Ok(ipv6_available) = disk(|| Ok(vela_platform::has_ipv6_connectivity())).await else {
            return;
        };
        if self.last_ipv6_available == Some(ipv6_available) {
            return;
        }
        let previous = self.last_ipv6_available;
        self.last_ipv6_available = Some(ipv6_available);
        if !self.settings.connected {
            return;
        }
        let repo = self.repo.clone();
        let injections = self.injections.clone();
        let payload = match disk(move || {
            let snapshot = repo.snapshot()?;
            let Some(id) = snapshot.selected else {
                return Ok(None);
            };
            Ok(Some(repo.effective(&id, injections)?))
        })
        .await
        {
            Ok(Some(payload)) => payload,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "failed to load active profile for IPv6 re-alignment");
                return;
            }
        };
        tracing::info!(
            previous_ipv6 = ?previous,
            ipv6_available,
            "network IPv6 connectivity changed; re-aligning runtime payload"
        );
        if let Err(error) = self.apply_payload(&payload).await {
            tracing::warn!(%error, "dynamic IPv6 re-alignment failed");
        }
    }

    async fn apply_network_automation_if_matched(&mut self) {
        self.last_network_env = Some(self.settings.network_env.clone());
        let Some(rule) = self
            .settings
            .network_automation
            .first_match(&self.settings.network_env)
            .cloned()
        else {
            self.settings.active_automation_rule = None;
            return;
        };
        let label = if rule.name.trim().is_empty() {
            rule.pattern.clone()
        } else {
            rule.name.clone()
        };
        self.settings.active_automation_rule = Some(label);
        if !self.settings.connected {
            return;
        }
        if let Some(mode) = rule.mode
            && self.settings.mode != mode
        {
            if let Err(error) = self.client.set_mode(mode).await {
                tracing::warn!(%error, "network automation failed to switch outbound mode");
            } else {
                self.settings.mode = mode;
            }
        }
        if let Some(proxy_enabled) = rule.system_proxy
            && self.settings.system_proxy != proxy_enabled
        {
            let result = if proxy_enabled {
                self.enable_system_proxy().await
            } else {
                self.restore_system_proxy().await
            };
            if let Err(error) = result {
                tracing::warn!(%error, "network automation failed to update system proxy");
            }
        }
    }
    fn trigger_node_geo_probe(&self) {
        if !self.settings.connected || !(self.settings.system_proxy || self.settings.tun) {
            return;
        }
        let concord_path = self.core.as_ref().map(|c| c.executable().to_path_buf());
        let connections = self.tx.connections.borrow().clone();
        self.node_geo.ensure_active_probed(
            concord_path,
            self.settings.mode,
            &self.proxies,
            &connections,
            self.settings.tun,
        );
    }

    fn capture_upstream_port(&self) -> u16 {
        if self.settings.connected && self.plugins.is_enabled(PLUGIN_ROUTING) {
            self.settings.mixed_port
        } else {
            0
        }
    }

    fn publish_settings(&self) {
        self.capture.set_upstream_port(self.capture_upstream_port());
        self.tx.settings.send_if_modified(|value| {
            if **value == self.settings {
                false
            } else {
                *value = Arc::new(self.settings.clone());
                true
            }
        });
        #[cfg(target_os = "macos")]
        let dashboard_secret = self
            .enhanced
            .as_ref()
            .map(|session| session.secret().to_owned())
            .unwrap_or_else(|| self.controller_secret.clone());
        #[cfg(not(target_os = "macos"))]
        let dashboard_secret = self.controller_secret.clone();
        let session = dashboard_session::DashboardSession {
            pid: std::process::id(),
            endpoint: self.client.endpoint.to_uri(),
            secret: dashboard_secret,
            connected: self.settings.connected,
            theme: self.settings.desktop.theme,
            language: self.settings.desktop.language,
        };
        let changed = self
            .published_dashboard_session
            .lock()
            .ok()
            .is_some_and(|mut guard| {
                if guard.as_ref() == Some(&session) {
                    false
                } else {
                    *guard = Some(session.clone());
                    true
                }
            });
        if changed {
            let root = self.repo.root().to_path_buf();
            tokio::spawn(async move {
                let _ = disk(move || dashboard_session::write_session_sync(&root, &session)).await;
            });
        }
    }

    async fn refresh(&mut self) -> Result<(), VelaError> {
        let (version, configs, proxies, rules) = tokio::join!(
            self.client.version(),
            self.client.configs(),
            self.client.proxies(),
            self.client.rules()
        );
        self.settings.core_version = version?;
        let configs = configs?;
        let port = |value: &Value| {
            value["mixed-port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .unwrap_or_default()
        };
        let desired_port = port(&self.injections);
        let mut mixed_port = port(&configs);
        if mixed_port == 0 && desired_port != 0 && self.core.is_some() {
            // Concord can bring up its controller even when the listener failed to bind.
            self.client.set_mixed_port(desired_port).await?;
            mixed_port = port(&self.client.configs().await?);
            if mixed_port != desired_port {
                return Err(VelaError::Unavailable(
                    "Concord’s mixed proxy listener is not ready".into(),
                ));
            }
        }
        self.settings.mode = serde_json::from_value(configs["mode"].clone()).unwrap_or_default();
        self.settings.tun = configs["tun"]["enable"].as_bool().unwrap_or_default();
        self.settings.mixed_port = mixed_port;
        self.settings.connected = true;
        self.proxies = proxies?;
        self.publish_proxies();
        let mut rule_snapshot = rules?;
        let repo = self.repo.clone();
        rule_snapshot.imported_count = disk(move || {
            let Some(selected) = repo.snapshot()?.selected else {
                return Ok(0);
            };
            let merge = repo.editor_workspace(&selected)?.documents.profile_merge;
            Ok(tools::count_imported_rules(&merge))
        })
        .await
        .unwrap_or(0);
        self.tx.rules.send_replace(Arc::new(rule_snapshot));
        Ok(())
    }

    fn publish_proxies(&self) {
        let mut snapshot = self.proxies.clone();
        if self.settings.managed_core && self.settings.mode != OutboundMode::Global {
            // Mihomo always supplies this selector for Global outbound mode.
            snapshot.groups.retain(|group| group.name != "GLOBAL");
        }
        self.tx.proxies.send_replace(Arc::new(snapshot));
    }

    async fn start_core(&mut self) -> Result<(), VelaError> {
        #[cfg(target_os = "macos")]
        if self.enhanced.is_some() {
            return self.refresh().await;
        }
        let core = self.core.as_mut().ok_or_else(|| {
            VelaError::Unavailable("external controllers are not owned by Vela".into())
        })?;
        if core.is_running()? {
            return self.refresh().await;
        }
        let r = self.repo.clone();
        let injections = self.injections.clone();
        let (profile_id, preferred_port) = disk(move || {
            let snapshot = r.snapshot()?;
            let id = snapshot
                .selected
                .ok_or_else(|| VelaError::Configuration("select a profile first".into()))?;
            let payload = r.effective(&id, injections)?;
            Ok((id, vela_config::mixed_port(&payload)?.unwrap_or(17_890)))
        })
        .await?;
        let listener = bind_stable_mixed_port(preferred_port).await?;
        let port = listener
            .local_addr()
            .map_err(|error| VelaError::Io(error.kind().to_string()))?
            .port();
        self.injections["mixed-port"] = port.into();
        let r = self.repo.clone();
        let injections = self.injections.clone();
        let shared = self.settings.lan_proxy.clone();
        let (payload, candidate, ipv6_available) = disk(move || {
            let ipv6_available = vela_platform::has_ipv6_connectivity();
            let payload = r.effective(&profile_id, injections)?;
            let payload = align_runtime_ipv6(&payload, ipv6_available)?;
            let payload = match shared {
                Some(proxy) => vela_config::add_lan_listener(&payload, &proxy)?,
                None => payload,
            };
            let candidate = r.write_candidate(&payload)?;
            Ok((payload, candidate, ipv6_available))
        })
        .await?;
        self.last_ipv6_available = Some(ipv6_available);
        let warnings = validate(core.executable(), &candidate).await?;
        let r = self.repo.clone();
        disk(move || r.commit_runtime(&payload)).await?;
        drop(listener);
        let _ = core.start().await?;
        self.settings.core_warnings = warnings;
        let readiness = self.wait_for_core().await;
        if readiness.is_err()
            && let Some(core) = &mut self.core
        {
            core.stop().await?;
        }
        readiness
    }

    async fn wait_for_core(&mut self) -> Result<(), VelaError> {
        tokio::time::timeout(Duration::from_secs(6), async {
            while self.refresh().await.is_err() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| VelaError::Unavailable("Concord’s controller did not become ready".into()))
    }

    async fn activate(&mut self, id: String) -> Result<(), VelaError> {
        if self.core.is_none() && !self.settings.connected {
            return Err(VelaError::Unavailable("controller is not connected".into()));
        }
        let r = self.repo.clone();
        let injections = self.injections.clone();
        let profile_id = id.clone();
        let payload = disk(move || r.effective(&profile_id, injections)).await?;
        let old = self.apply_payload(&payload).await?;
        let r = self.repo.clone();
        let selected = disk(move || {
            r.select(&id)?;
            r.snapshot()
        })
        .await;
        match selected {
            Ok(snapshot) => {
                self.tx.profiles.send_replace(Arc::new(snapshot));
            }
            Err(error) => {
                self.restore_payload(old.as_deref(), true).await?;
                return Err(error);
            }
        }
        if self.settings.connected {
            self.refresh().await?;
        }
        Ok(())
    }

    async fn restore_payload(&self, old: Option<&str>, reload: bool) -> Result<(), VelaError> {
        let live_result = if reload
            && self.settings.connected
            && let Some(old) = old
        {
            self.reload_payload(old).await
        } else {
            Ok(())
        };
        let r = self.repo.clone();
        let old = old.map(str::to_owned);
        let disk_result = disk(move || r.restore_runtime(old.as_deref())).await;
        live_result.and(disk_result)
    }

    async fn apply_payload(&mut self, payload: &str) -> Result<Option<String>, VelaError> {
        let repo = self.repo.clone();
        let staged = payload.to_owned();
        let lan_proxy = self.settings.lan_proxy.clone();
        let (candidate, old, port, staged, ipv6_available) = disk(move || {
            let ipv6_available = vela_platform::has_ipv6_connectivity();
            let staged = align_runtime_ipv6(&staged, ipv6_available)?;
            let staged = match lan_proxy {
                Some(proxy) => vela_config::add_lan_listener(&staged, &proxy)?,
                None => staged,
            };
            Ok((
                repo.write_candidate(&staged)?,
                repo.runtime_payload()?,
                vela_config::mixed_port(&staged)?,
                staged,
                ipv6_available,
            ))
        })
        .await?;
        self.last_ipv6_available = Some(ipv6_available);
        if let Some(core) = &self.core {
            self.settings.core_warnings = validate(core.executable(), &candidate).await?;
        }
        if self.settings.system_proxy && port != Some(self.settings.mixed_port) {
            self.restore_system_proxy().await?;
        }
        let r = self.repo.clone();
        let contents = staged.clone();
        disk(move || r.commit_runtime(&contents)).await?;
        if self.settings.connected
            && let Err(error) = self.reload_payload(&staged).await
        {
            self.restore_payload(old.as_deref(), false).await?;
            return Err(error);
        }
        Ok(old)
    }

    async fn reload_payload(&self, payload: &str) -> Result<(), VelaError> {
        #[cfg(target_os = "macos")]
        if let Some(session) = &self.enhanced {
            let config = enhanced::configuration(payload, self.settings.mode)?;
            let path = session.stage(config).await?;
            return self.client.reload_path(&path).await;
        }
        self.client.reload(payload).await
    }

    async fn set_lan_sharing(&mut self, enabled: bool) -> Result<(), VelaError> {
        if self.settings.lan_proxy.is_some() == enabled {
            return Ok(());
        }
        if self.core.is_none() || !self.settings.connected {
            return Err(VelaError::Unavailable(
                "Connect a Vela-managed core to share its proxy".into(),
            ));
        }
        let repo = self.repo.clone();
        let payload = disk(move || {
            let payload = repo.runtime_payload()?.ok_or_else(|| {
                VelaError::Configuration("managed runtime configuration is missing".into())
            })?;
            if enabled {
                Ok(payload)
            } else {
                vela_config::remove_lan_listener(&payload)
            }
        })
        .await?;
        let current = if enabled {
            Some(crate::lan::create().await?)
        } else {
            None
        };
        let previous = std::mem::replace(&mut self.settings.lan_proxy, current);
        let old_payload = match self.apply_payload(&payload).await {
            Ok(old) => old,
            Err(error) => {
                self.settings.lan_proxy = previous;
                return Err(error);
            }
        };
        if let Some(proxy) = &self.settings.lan_proxy
            && !matches!(
                tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::net::TcpStream::connect(proxy.address)
                )
                .await,
                Ok(Ok(_))
            )
        {
            self.settings.lan_proxy = previous;
            self.restore_payload(old_payload.as_deref(), true).await?;
            return Err(VelaError::Unavailable(
                "Concord could not open the LAN listener".into(),
            ));
        }
        self.client.set_mode(self.settings.mode).await?;
        Ok(())
    }

    async fn refresh_profile(&mut self, id: String) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let profile_id = id.clone();
        let (url, active) = disk(move || {
            Ok((
                repo.subscription_url(&profile_id)?,
                repo.snapshot()?.selected.as_deref() == Some(&profile_id),
            ))
        })
        .await?;
        let download = download_profile(&url).await?;
        let old = if active {
            let repo = self.repo.clone();
            let profile_id = id.clone();
            let base = download.yaml.clone();
            let injections = self.injections.clone();
            let payload =
                disk(move || repo.effective_with_base(&profile_id, &base, injections)).await?;
            self.apply_payload(&payload).await?
        } else {
            None
        };
        let repo = self.repo.clone();
        match disk(move || repo.replace_subscription(&id, download)).await {
            Ok(snapshot) => {
                self.tx.profiles.send_replace(Arc::new(snapshot));
            }
            Err(error) => {
                if active {
                    self.restore_payload(old.as_deref(), true).await?;
                }
                return Err(error);
            }
        }
        if active && self.settings.connected {
            self.refresh().await?;
        }
        Ok(())
    }

    async fn execute(&mut self, command: AppCommand) -> Result<(), VelaError> {
        match command {
            AppCommand::SetMode(mode) => {
                self.client.set_mode(mode).await?;
                self.refresh().await?;
            }
            AppCommand::SetTun(enabled) => {
                #[cfg(target_os = "macos")]
                if self.core.is_some() {
                    return self.set_enhanced(enabled).await;
                }
                #[cfg(not(target_os = "macos"))]
                if enabled && self.core.is_some() {
                    return Err(VelaError::Unavailable(
                        "TUN Mode requires a privileged controller".into(),
                    ));
                }
                self.client.set_tun(enabled).await?;
                self.refresh().await?;
            }
            AppCommand::SetSystemProxy(enabled) => {
                if enabled {
                    self.enable_system_proxy().await?;
                } else {
                    self.restore_system_proxy().await?;
                }
            }
            AppCommand::SelectProxy { group, node } => {
                self.client.select_proxy(&group, &node).await?;
                self.refresh().await?;
            }
            AppCommand::TestDelay { name } => {
                self.delays(vec![name]).await;
            }
            AppCommand::TestAllDelays => {
                let names: std::collections::BTreeSet<_> = self
                    .proxies
                    .groups
                    .iter()
                    .flat_map(|g| g.nodes.iter().map(|n| n.name.clone()))
                    .collect();
                self.delays(names.into_iter().collect()).await;
            }
            AppCommand::Disconnect { id } => self.client.disconnect(Some(&id)).await?,
            AppCommand::DisconnectAll => self.client.disconnect(None).await?,
            AppCommand::ClearLogs => {
                let _ = self.events.send(Event::ClearLogs).await;
            }
            AppCommand::ClearHistory => {
                let _ = self.events.send(Event::ClearHistory).await;
            }
            AppCommand::ImportProfile { source, name } => {
                let data = download_profile(&source).await?;
                let r = self.repo.clone();
                let snapshot = disk(move || {
                    r.import(name, source, data)?;
                    r.snapshot()
                })
                .await?;
                self.tx.profiles.send_replace(Arc::new(snapshot));
            }
            AppCommand::ActivateProfile { id } => self.activate(id).await?,
            AppCommand::OpenDataDirectory => tools::open_data_directory(self.repo.root()).await?,
            AppCommand::SetLanSharing(enabled) => self.set_lan_sharing(enabled).await?,
            AppCommand::RefreshProfile { id } => self.refresh_profile(id).await?,
            AppCommand::RenameProfile { id, name } => {
                let repo = self.repo.clone();
                let snapshot = disk(move || repo.rename(&id, &name)).await?;
                self.tx.profiles.send_replace(Arc::new(snapshot));
            }
            AppCommand::RemoveProfile { id } => {
                let repo = self.repo.clone();
                let snapshot = disk(move || repo.remove_inactive(&id)).await?;
                self.tx.profiles.send_replace(Arc::new(snapshot));
            }
            AppCommand::StartCore => self.start_core().await?,
            AppCommand::UseCustomCore(path) => self.use_custom_core(path).await?,
            AppCommand::ResetBundledCore => self.reset_bundled_core().await?,
            AppCommand::ImportRouteModule { source, name } => {
                self.import_route_module(source, name).await?;
            }
            AppCommand::ToggleRouteModule { id, enabled } => {
                self.toggle_route_module(id, enabled).await?;
            }
            AppCommand::RemoveRouteModule { id } => {
                self.remove_route_module(id).await?;
            }
            AppCommand::DismissCoreWarnings => {
                self.settings.core_warnings.clear();
            }
            AppCommand::StopCore => {
                self.restore_system_proxy().await?;
                #[cfg(target_os = "macos")]
                self.stop_enhanced().await?;
                if let Some(core) = &mut self.core {
                    core.stop().await?;
                } else {
                    return Err(VelaError::Unavailable(
                        "external controllers are not owned by Vela".into(),
                    ));
                }
                self.settings.connected = false;
                self.settings.lan_proxy = None;
            }
            AppCommand::DismissError => {
                self.settings.error = None;
            }
            AppCommand::Refresh => self.refresh().await?,
            AppCommand::RememberDashboard(placement) => self.remember_dashboard(placement).await?,
            AppCommand::UpdateDesktop(setting) => self.update_desktop(setting).await?,
            AppCommand::UpdateProxyBypass(bypass) => self.update_proxy_bypass(bypass).await?,
            AppCommand::UpdateNetworkAutomation(automation) => {
                self.update_network_automation(automation).await?
            }
            AppCommand::ReinstallService => {
                #[cfg(target_os = "macos")]
                {
                    self.reinstall_service().await?;
                }
                #[cfg(not(target_os = "macos"))]
                {
                    return Err(VelaError::Unavailable(
                        "Privileged service management is not implemented on this platform".into(),
                    ));
                }
            }
            AppCommand::UninstallService => {
                #[cfg(target_os = "macos")]
                {
                    self.uninstall_service().await?;
                }
                #[cfg(not(target_os = "macos"))]
                {
                    return Err(VelaError::Unavailable(
                        "Privileged service management is not implemented on this platform".into(),
                    ));
                }
            }
            AppCommand::SetLoginItem(enabled) => {
                self.settings.login_item =
                    disk(move || vela_platform::set_login_item(enabled)).await?;
            }
            AppCommand::OpenLoginItemsSettings => {
                disk(vela_platform::open_login_items_settings).await?
            }
        }
        Ok(())
    }

    async fn reload_active_for_modules(&mut self) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let selected = disk(move || Ok(repo.snapshot()?.selected)).await?;
        if let Some(id) = selected
            && (self.settings.connected || self.core.is_some())
        {
            let repo = self.repo.clone();
            let injections = self.injections.clone();
            let payload = disk(move || repo.effective(&id, injections)).await?;
            let _ = self.apply_payload(&payload).await?;
            if self.settings.connected {
                let _ = self.refresh().await;
            }
        }
        Ok(())
    }

    async fn import_route_module(&mut self, source: String, name: String) -> Result<(), VelaError> {
        let trimmed = source.trim().to_owned();
        let (content, origin) = if trimmed.starts_with("http://") || trimmed.starts_with("https://")
        {
            let client = reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(30))
                .build()
                .map_err(|_| VelaError::Transport)?;
            let resp = client
                .get(&trimmed)
                .send()
                .await
                .map_err(|_| VelaError::Transport)?;
            if !resp.status().is_success() {
                return Err(VelaError::SubscriptionHttp {
                    status: resp.status().as_u16(),
                });
            }
            let text = resp.text().await.map_err(|_| VelaError::Response)?;
            (text, Some(trimmed))
        } else if std::path::Path::new(&trimmed).is_file() {
            let p = trimmed.clone();
            let text = disk(move || {
                std::fs::read_to_string(&p).map_err(|e| VelaError::Io(e.kind().to_string()))
            })
            .await?;
            (text, Some(trimmed))
        } else {
            (trimmed, None)
        };
        let repo = self.repo.clone();
        let modules = disk(move || {
            let _ = repo.import_route_module(name, origin, content)?;
            Ok(repo.route_modules())
        })
        .await?;
        self.settings.route_modules = modules;
        self.reload_active_for_modules().await
    }

    async fn toggle_route_module(&mut self, id: String, enabled: bool) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let modules = disk(move || repo.toggle_route_module(&id, enabled)).await?;
        self.settings.route_modules = modules;
        self.reload_active_for_modules().await
    }

    async fn remove_route_module(&mut self, id: String) -> Result<(), VelaError> {
        let repo = self.repo.clone();
        let modules = disk(move || repo.remove_route_module(&id)).await?;
        self.settings.route_modules = modules;
        self.reload_active_for_modules().await
    }

    async fn delays(&mut self, names: Vec<String>) {
        let client = self.client.clone();
        let mut pool = stream::iter(names)
            .map(move |name| {
                let client = client.clone();
                async move {
                    let delay = client.delay(&name).await.ok();
                    (name, delay)
                }
            })
            .buffer_unordered(8);
        while let Some((name, delay)) = pool.next().await {
            self.stability.record(&name, delay);
            for group in &mut self.proxies.groups {
                for node in &mut group.nodes {
                    if node.name == name {
                        node.delay_ms = delay;
                    }
                }
            }
            self.publish_proxies();
        }
    }
}

fn restore_proxy(proxy: &dyn SystemProxy, repo: &ProfileRepository) -> Result<(), VelaError> {
    if let Some(journal) = repo.proxy_journal()? {
        proxy.recover(&journal)?;
        repo.remove_proxy_journal()
    } else {
        proxy.restore()
    }
}

fn configured_core(repo: &ProfileRepository, preference: &CorePreference) -> PathBuf {
    resolve_core(repo.root(), preference.custom.as_deref())
}

async fn feed(client: EngineClient, kind: StreamKind, events: mpsc::Sender<Event>) {
    let mut backoff = Duration::from_millis(250);
    loop {
        if let Ok(mut socket) = client.stream(kind).await {
            loop {
                let next = tokio::time::timeout(Duration::from_secs(30), socket.next()).await;
                let Ok(Some(Ok(message))) = next else {
                    break;
                };
                if message.is_close() {
                    break;
                }
                if let Ok(text) = message.to_text()
                    && let Ok(value) = serde_json::from_str(text)
                {
                    backoff = Duration::from_millis(250);
                    if events.send(Event::Frame(kind, value)).await.is_err() {
                        return;
                    }
                }
            }
        }
        if events.send(Event::Offline(kind)).await.is_err() {
            return;
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

fn redact(message: &str, secret: &str) -> String {
    let lower = message.to_lowercase();
    if ["authorization", "secret", "token=", "password"]
        .iter()
        .any(|s| lower.contains(s))
    {
        return "[redacted sensitive log entry]".into();
    }
    let clean = if secret.is_empty() {
        message.into()
    } else {
        message.replace(secret, "[redacted]")
    };
    clean
        .split_whitespace()
        .map(|part| {
            if let Some((scheme, address)) = part.split_once("://") {
                let authority = address.split(['/', '?', '#']).next().unwrap_or_default();
                let host = authority.rsplit('@').next().unwrap_or_default();
                if address == host {
                    part.to_owned()
                } else {
                    format!("{scheme}://{host}/[redacted]")
                }
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

async fn aggregate(
    mut events: mpsc::Receiver<Event>,
    tx: Publishers,
    secret: String,
    data_root: Option<PathBuf>,
) {
    let mut state = Aggregator::default();
    let mut dns_stream = super::observability::DnsStreamTracker::new(tx.dns_stream.clone());
    let mut history = data_root.as_deref().map(|root| {
        super::observability::TrafficHistoryTracker::load(root, tx.traffic_history.clone())
    });
    let mut traffic = TrafficSample::default();
    let mut memory = 0;
    let mut active = Vec::new();
    let mut totals = None;
    let mut logs_dirty = false;
    let mut telemetry_tick = tokio::time::interval(Duration::from_secs(1));
    let mut log_tick = tokio::time::interval(Duration::from_millis(100));
    telemetry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    log_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { break };
                match event {
                    Event::Frame(StreamKind::Traffic, value) => {
                        traffic = TrafficSample { upload: value["up"].as_u64().unwrap_or_default(), download:value["down"].as_u64().unwrap_or_default() };
                        if let (Some(up), Some(down)) = (value["upTotal"].as_u64(), value["downTotal"].as_u64()) { totals = Some((up,down)); }
                    }
                    Event::Frame(StreamKind::Memory, value) => memory = value["inuse"].as_u64().unwrap_or_default(),
                    Event::Frame(StreamKind::Connections, value) => { if let Ok(connections) = decode_connections(&value) { active = connections; } }
                    Event::Frame(StreamKind::Logs, value) => {
                        if let Some(message) = value["payload"].as_str().or_else(|| value["message"].as_str()) {
                            let level = value["type"].as_str().or_else(|| value["level"].as_str())
                                .map_or(LogLevel::Info, LogLevel::from_controller);
                            let clean = redact(message, &secret);
                            dns_stream.ingest_log_line(&clean);
                            state.log(level, clean);
                            logs_dirty = true;
                        }
                    }
                    Event::ClearHistory => { state.clear_history(); tx.connections.send_replace(Arc::new(state.connections.clone())); }
                    Event::ClearLogs => { state.logs.clear(); logs_dirty = true; }
                    Event::ClearDnsStream => { dns_stream.clear(); }
                    Event::DnsQuery(q) => {
                        dns_stream.record(q.domain, q.record_type, q.answer, q.upstream, q.elapsed_ms, q.cached);
                    }
                    Event::Offline(StreamKind::Traffic) => traffic = TrafficSample::default(),
                    Event::Offline(StreamKind::Connections) => active.clear(),
                    Event::Offline(StreamKind::Memory) => memory = 0,
                    Event::Offline(StreamKind::Logs) => {},
                }
            }
            _ = telemetry_tick.tick() => {
                let revision = state.connections.revision;
                state.ingest(traffic.clone(), active.clone()); state.telemetry.memory = memory;
                if let Some((up,down)) = totals { state.telemetry.upload_total = up; state.telemetry.download_total = down; }
                if let Some(tracker) = &mut history {
                    tracker.ingest(state.telemetry.upload_total, state.telemetry.download_total, &state.connections);
                }
                tx.telemetry.send_replace(Arc::new(state.telemetry.clone()));
                if state.connections.revision != revision { tx.connections.send_replace(Arc::new(state.connections.clone())); }
            }
            _ = log_tick.tick(), if logs_dirty => {
                tx.logs.send_replace(Arc::new(LogSnapshot { entries:state.logs.iter().cloned().collect() })); logs_dirty = false;
            }
        }
    }
    if let Some(mut tracker) = history {
        tracker.flush();
    }
}

/// Binds `preferred_port` with bounded retries so an exiting sidecar or privileged TUN core
/// finishes closing its listener during restarts/updates without forcing a random port jump.
async fn bind_stable_mixed_port(preferred_port: u16) -> Result<tokio::net::TcpListener, VelaError> {
    if preferred_port != 0 {
        for attempt in 0..25 {
            match tokio::net::TcpListener::bind(("127.0.0.1", preferred_port)).await {
                Ok(listener) => return Ok(listener),
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                    if attempt < 24 {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
                Err(error) => return Err(VelaError::Io(error.kind().to_string())),
            }
        }
        for offset in 1..=10u16 {
            let Some(candidate) = preferred_port.checked_add(offset) else {
                break;
            };
            match tokio::net::TcpListener::bind(("127.0.0.1", candidate)).await {
                Ok(listener) => return Ok(listener),
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(error) => return Err(VelaError::Io(error.kind().to_string())),
            }
        }
    }
    tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|error| VelaError::Io(error.kind().to_string()))
}

#[cfg(target_os = "macos")]
pub(super) async fn wait_for_port_release(port: u16) {
    if port == 0 {
        return;
    }
    for _ in 0..20 {
        match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
            Ok(listener) => {
                drop(listener);
                return;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                tokio::time::sleep(Duration::from_millis(75)).await;
            }
            Err(_) => return,
        }
    }
}

fn align_runtime_ipv6(payload: &str, ipv6_available: bool) -> Result<String, VelaError> {
    if ipv6_available {
        return Ok(payload.to_owned());
    }
    let mut config = vela_config::decode_yaml(payload)?;
    if let Some(map) = config.as_object_mut() {
        map.insert("ipv6".into(), Value::Bool(false));
        if let Some(dns) = map.get_mut("dns").and_then(Value::as_object_mut) {
            dns.insert("ipv6".into(), Value::Bool(false));
        }
    }
    vela_config::encode_yaml(&config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuntimeEngine;
    use vela_engine::mock_server::MockEngineServer;

    #[test]
    fn logs_redact_secrets_headers_and_subscription_queries() {
        assert_eq!(
            redact("Authorization: Bearer private", ""),
            "[redacted sensitive log entry]"
        );
        assert!(!redact("loading https://example.com/sub?key=private", "").contains("private"));
        assert_eq!(
            redact(
                "https://user:password-value@example.com/subscription-id",
                ""
            ),
            "[redacted sensitive log entry]"
        );
        assert_eq!(
            redact(
                "https://user:private@example.com/opaque-subscription-token",
                ""
            ),
            "https://example.com/[redacted]"
        );
        assert!(!redact("unexpected private value", "private").contains("private"));
    }

    #[tokio::test]
    async fn controller_reaches_stores_and_commands_preserve_profile_on_failure()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = MockEngineServer::tcp("secret").await?;
        let endpoint = match &server.endpoint {
            ControllerEndpoint::Http(url) => url.to_string(),
            _ => return Err("expected TCP".into()),
        };
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("vela");
        let engine = RuntimeEngine::start_options(RuntimeOptions {
            controller: Some(endpoint),
            secret: Some("secret".into()),
            data_home: Some(root.clone()),
            ..Default::default()
        })?;
        let handle = engine.handle.clone();
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut settings = handle.settings.clone();
            while !settings.borrow_and_update().connected {
                settings.changed().await?;
            }
            handle.send(AppCommand::SetMode(OutboundMode::Global))?;
            while settings.borrow_and_update().mode != OutboundMode::Global {
                settings.changed().await?;
            }
            let mut telemetry = handle.telemetry.clone();
            while telemetry.borrow_and_update().traffic.download == 0 {
                telemetry.changed().await?;
            }
            assert_eq!(telemetry.borrow().traffic.download, 4096);
            let mut proxies = handle.proxies.clone();
            handle.send(AppCommand::SelectProxy {
                group: "Proxy".into(),
                node: "JP-01".into(),
            })?;
            while proxies
                .borrow_and_update()
                .groups
                .first()
                .is_none_or(|g| g.selected != "JP-01")
            {
                proxies.changed().await?;
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
        .await??;
        let before = handle.profiles.borrow().selected.clone();
        let bad = dir.path().join("invalid.yaml");
        tokio::fs::write(&bad, "mixed-port: 70000\n").await?;
        handle.send(AppCommand::ImportProfile {
            source: bad.to_string_lossy().into(),
            name: "Invalid port".into(),
        })?;
        let mut profiles = handle.profiles.clone();
        tokio::time::timeout(Duration::from_secs(3), async {
            while profiles.borrow_and_update().profiles.len() < 2 {
                profiles.changed().await?;
            }
            Ok::<_, tokio::sync::watch::error::RecvError>(())
        })
        .await??;
        let id = profiles
            .borrow()
            .profiles
            .iter()
            .find(|p| p.name == "Invalid port")
            .ok_or("import missing")?
            .id
            .clone();
        handle.send(AppCommand::ActivateProfile { id })?;
        let mut settings = handle.settings.clone();
        tokio::time::timeout(Duration::from_secs(3), async {
            while settings.borrow_and_update().error.is_none() {
                settings.changed().await?;
            }
            Ok::<_, tokio::sync::watch::error::RecvError>(())
        })
        .await??;
        assert_eq!(handle.profiles.borrow().selected, before);
        assert!(!root.join("runtime-config.yaml").exists());
        let placement = DashboardPlacement {
            origin: [98.0, 112.5],
            size: [980.0, 720.0],
            pinned: true,
            columns: Default::default(),
        };
        handle.send(AppCommand::RememberDashboard(placement.clone()))?;
        tokio::time::timeout(Duration::from_secs(3), handle.shutdown()).await?;
        assert_eq!(
            ProfileRepository::open(root)?.dashboard_placement(),
            Some(placement)
        );
        Ok(())
    }

    #[tokio::test]
    async fn bind_stable_mixed_port_recovers_preferred_port_after_brief_release()
    -> Result<(), Box<dyn std::error::Error>> {
        let holder = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = holder.local_addr()?.port();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(220)).await;
            drop(holder);
        });
        let bound = bind_stable_mixed_port(port).await?;
        assert_eq!(bound.local_addr()?.port(), port);
        Ok(())
    }

    #[test]
    fn align_runtime_ipv6_disables_ipv6_on_ipv4_only_hosts() -> Result<(), VelaError> {
        let yaml = "mixed-port: 7897\nipv6: true\ndns:\n  enable: true\n  ipv6: true\n";
        let unchanged = align_runtime_ipv6(yaml, true)?;
        assert_eq!(unchanged, yaml);

        let aligned = align_runtime_ipv6(yaml, false)?;
        let decoded = vela_config::decode_yaml(&aligned)?;
        assert_eq!(decoded["ipv6"], false);
        assert_eq!(decoded["dns"]["ipv6"], false);
        assert_eq!(decoded["dns"]["enable"], true);
        Ok(())
    }
}
