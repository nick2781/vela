//! Session discovery and read-only attach runtime for the standalone Vela Dashboard app.
use super::{
    Event, Publishers, RuntimeCommand, RuntimeOptions, StopSignal, aggregate, disk, feed, tools,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use vela_config::{ProfileRepository, data_directory, write_atomic};
use vela_domain::*;
use vela_mihomo::{ControllerEndpoint, MihomoClient, StreamKind};

const SESSION_FILE: &str = "dashboard-session.json";
const FOCUS_FILE: &str = "dashboard-focus.txt";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DashboardSession {
    pub pid: u32,
    pub endpoint: String,
    pub secret: String,
    pub connected: bool,
    pub theme: ThemePreference,
    pub language: LanguagePreference,
}

fn theme_to_str(theme: ThemePreference) -> &'static str {
    match theme {
        ThemePreference::System => "system",
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    }
}

fn theme_from_str(raw: &str) -> ThemePreference {
    match raw {
        "light" => ThemePreference::Light,
        "dark" => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

fn language_to_str(language: LanguagePreference) -> &'static str {
    match language {
        LanguagePreference::System => "system",
        LanguagePreference::En => "en",
        LanguagePreference::ZhCn => "zh-CN",
    }
}

fn language_from_str(raw: &str) -> LanguagePreference {
    match raw {
        "en" => LanguagePreference::En,
        "zh-CN" => LanguagePreference::ZhCn,
        _ => LanguagePreference::System,
    }
}

fn parse_session(bytes: &[u8]) -> Option<DashboardSession> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    Some(DashboardSession {
        pid: value.get("pid")?.as_u64()? as u32,
        endpoint: value.get("endpoint")?.as_str()?.to_owned(),
        secret: value
            .get("secret")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        connected: value
            .get("connected")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        theme: value
            .get("theme")
            .and_then(Value::as_str)
            .map(theme_from_str)
            .unwrap_or_default(),
        language: value
            .get("language")
            .and_then(Value::as_str)
            .map(language_from_str)
            .unwrap_or_default(),
    })
}

pub(super) fn write_session_sync(root: &Path, session: &DashboardSession) -> Result<(), VelaError> {
    let path = root.join(SESSION_FILE);
    let payload = json!({
        "pid": session.pid,
        "endpoint": session.endpoint,
        "secret": session.secret,
        "connected": session.connected,
        "theme": theme_to_str(session.theme),
        "language": language_to_str(session.language),
    })
    .to_string();
    write_atomic(&path, payload.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub(super) fn clear_session_sync(root: &Path, pid: u32) {
    let path = root.join(SESSION_FILE);
    let Ok(bytes) = std::fs::read(&path) else {
        return;
    };
    if let Some(existing) = parse_session(&bytes)
        && existing.pid == pid
    {
        let _ = std::fs::remove_file(&path);
    }
}

fn read_session_sync(root: &Path) -> Option<DashboardSession> {
    let bytes = std::fs::read(root.join(SESSION_FILE)).ok()?;
    parse_session(&bytes)
}

pub fn request_process_focus(process: &str) {
    if process.is_empty() {
        return;
    }
    if let Ok(root) = data_directory() {
        let _ = write_atomic(&root.join(FOCUS_FILE), process.as_bytes());
    }
}

pub fn take_process_focus() -> Option<String> {
    let root = data_directory().ok()?;
    let path = root.join(FOCUS_FILE);
    let content = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let trimmed = content.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) async fn run_dashboard_client(
    options: RuntimeOptions,
    tx: Publishers,
    mut commands: mpsc::Receiver<RuntimeCommand>,
    mut stop: StopSignal,
) {
    let data_home = options.data_home;
    let repo = match disk(move || {
        let root = data_home.map_or_else(data_directory, Ok)?;
        ProfileRepository::open(root)
    })
    .await
    {
        Ok(repo) => repo,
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

    let root: PathBuf = repo.root().to_path_buf();
    let r = repo.clone();
    let (dashboard, desktop, initial_session) = disk(move || {
        let dashboard = r.dashboard_placement();
        let desktop = r.desktop_preferences();
        let session = read_session_sync(r.root());
        Ok((dashboard, desktop, session))
    })
    .await
    .unwrap_or((None, DesktopPreferences::default(), None));

    let mut settings = SettingsSnapshot {
        dashboard,
        desktop,
        ..Default::default()
    };
    if let Some(session) = &initial_session {
        settings.desktop.theme = session.theme;
        settings.desktop.language = session.language;
        settings.connected = session.connected;
    }
    tx.settings.send_replace(Arc::new(settings.clone()));

    let (events_tx, events) = mpsc::channel(256);
    let initial_secret = initial_session
        .as_ref()
        .map(|s| s.secret.clone())
        .unwrap_or_default();
    let aggregator = tokio::spawn(aggregate(events, tx.clone(), initial_secret, None));

    let mut active_key: Option<(String, String)> = None;
    let mut client: Option<MihomoClient> = None;
    let mut streams: Vec<tokio::task::JoinHandle<()>> = Vec::new();

    let attach_session = |session: Option<DashboardSession>,
                          active_key: &mut Option<(String, String)>,
                          client: &mut Option<MihomoClient>,
                          streams: &mut Vec<tokio::task::JoinHandle<()>>,
                          settings: &mut SettingsSnapshot| {
        match session {
            Some(session) => {
                settings.desktop.theme = session.theme;
                settings.desktop.language = session.language;
                let next_key = (session.endpoint.clone(), session.secret.clone());
                if active_key.as_ref() != Some(&next_key) {
                    for task in streams.drain(..) {
                        task.abort();
                    }
                    if let Ok(endpoint) = ControllerEndpoint::parse(&session.endpoint)
                        && let Ok(next_client) = MihomoClient::new(
                            endpoint,
                            (!session.secret.is_empty()).then_some(session.secret.as_str()),
                        )
                    {
                        *streams = StreamKind::ALL
                            .into_iter()
                            .map(|kind| {
                                tokio::spawn(feed(next_client.clone(), kind, events_tx.clone()))
                            })
                            .collect();
                        *client = Some(next_client);
                        *active_key = Some(next_key);
                    } else {
                        *client = None;
                        *active_key = None;
                    }
                }
                settings.connected = session.connected && client.is_some();
            }
            None => {
                if active_key.take().is_some() {
                    for task in streams.drain(..) {
                        task.abort();
                    }
                    *client = None;
                }
                settings.connected = false;
            }
        }
        tx.settings.send_if_modified(|current| {
            if **current == *settings {
                false
            } else {
                *current = Arc::new(settings.clone());
                true
            }
        });
    };

    attach_session(
        initial_session,
        &mut active_key,
        &mut client,
        &mut streams,
        &mut settings,
    );

    let mut poll = tokio::time::interval(Duration::from_secs(1));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            _ = stop.requested.changed() => break,
            command = commands.recv() => {
                let Some(command) = command else { break };
                match command {
                    RuntimeCommand::Action(AppCommand::DisconnectAll) => {
                        if let Some(c) = client.clone() {
                            let _ = c.disconnect(None).await;
                        }
                    }
                    RuntimeCommand::Action(AppCommand::ClearHistory) => {
                        let _ = events_tx.send(Event::ClearHistory).await;
                    }
                    RuntimeCommand::Action(AppCommand::ClearLogs) => {
                        let _ = events_tx.send(Event::ClearLogs).await;
                    }
                    RuntimeCommand::Action(AppCommand::RememberDashboard(placement)) => {
                        if placement.valid() {
                            let saved = placement.normalized();
                            let to_write = saved.clone();
                            let repo = repo.clone();
                            let _ = disk(move || repo.remember_dashboard(to_write)).await;
                            settings.dashboard = Some(saved);
                        }
                    }
                    RuntimeCommand::QueryDns { name, kind, reply } => {
                        if let Some(c) = client.clone() {
                            tokio::spawn(async move {
                                let _ = reply.send(c.query_dns(&name, kind).await);
                            });
                        } else {
                            let _ = reply.send(Err(VelaError::Unavailable("Vela core is not connected".into())));
                        }
                    }
                    RuntimeCommand::FlushResolver { cache, reply } => {
                        if let Some(c) = client.clone() {
                            tokio::spawn(async move {
                                let _ = reply.send(c.flush_resolver_cache(cache).await);
                            });
                        } else {
                            let _ = reply.send(Err(VelaError::Unavailable("Vela core is not connected".into())));
                        }
                    }
                    RuntimeCommand::ExportLogs { path, snapshot, filter, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_logs(path, snapshot, filter).await);
                        });
                    }
                    _ => {}
                }
            }
            _ = poll.tick() => {
                let root_dir = root.clone();
                let session = disk(move || Ok(read_session_sync(&root_dir)))
                    .await
                    .ok()
                    .flatten();
                attach_session(
                    session,
                    &mut active_key,
                    &mut client,
                    &mut streams,
                    &mut settings,
                );
            }
        }
    }

    let mut pending_placement = None;
    while let Ok(command) = commands.try_recv() {
        if let RuntimeCommand::Action(AppCommand::RememberDashboard(placement)) = command {
            pending_placement = Some(placement);
        }
    }
    if let Some(placement) = pending_placement
        && placement.valid()
    {
        let repo = repo.clone();
        let _ = disk(move || repo.remember_dashboard(placement)).await;
    }

    for task in streams {
        task.abort();
    }
    aggregator.abort();
    let _ = stop.complete.send(true);
}
