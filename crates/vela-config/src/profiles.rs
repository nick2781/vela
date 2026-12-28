use crate::{compose_documents, editor::parse_yaml, encode_yaml};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;
use vela_domain::{
    CorePreference, DashboardPlacement, DesktopPreferences, NetworkAutomationSettings, Profile,
    ProfileDocument, ProfileDocuments, ProfileEdit, ProfileSnapshot, ProfileWorkspace,
    ProxyBypassSettings, RouteModule, RouteModuleFormat, SubscriptionUsage, VelaError,
};

mod verge;

pub(crate) const LIMIT: usize = 16 * 1024 * 1024;

fn io(error: std::io::Error) -> VelaError {
    VelaError::Io(error.kind().to_string())
}
fn invalid(message: &str) -> VelaError {
    VelaError::Configuration(message.into())
}

fn ensure_destination(path: &Path) -> Result<(), VelaError> {
    let protected = |path: &Path| {
        path.components().any(|part| {
            matches!(
                part.as_os_str().to_string_lossy().to_lowercase().as_str(),
                "clash-verge-rev" | "io.github.clash-verge-rev.clash-verge-rev" | "clash-verge"
            )
        })
    };
    if protected(path)
        || path
            .ancestors()
            .filter_map(|p| fs::canonicalize(p).ok())
            .any(|p| protected(&p))
    {
        return Err(invalid(
            "Clash Verge Rev directories are read-only import sources",
        ));
    }
    Ok(())
}

/// All config writes, including index and backups, use this one atomic primitive.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), VelaError> {
    ensure_destination(path)?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("missing destination directory"))?;
    fs::create_dir_all(parent).map_err(io)?;
    if path.exists() {
        let old = fs::read(path).map_err(io)?;
        let backup = path.with_extension(format!(
            "{}.bak",
            path.extension()
                .and_then(|v| v.to_str())
                .unwrap_or("config")
        ));
        replace(&backup, &old)?;
    }
    replace(path, contents)
}

fn replace(path: &Path, contents: &[u8]) -> Result<(), VelaError> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid("missing destination directory"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(io)?;
    temporary.write_all(contents).map_err(io)?;
    temporary.as_file().sync_all().map_err(io)?;
    temporary.persist(path).map_err(|e| io(e.error))?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(io)?;
    Ok(())
}

fn yaml(source: &str) -> Result<Value, VelaError> {
    parse_yaml(source).map_err(|(message, _)| VelaError::Configuration(message))
}

pub fn mixed_port(source: &str) -> Result<Option<u16>, VelaError> {
    Ok(yaml(source)?
        .get("mixed-port")
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok()))
}

pub fn add_lan_listener(source: &str, proxy: &vela_domain::LanProxy) -> Result<String, VelaError> {
    use serde_json::json;
    let mut value = yaml(source)?;
    let listeners = &mut value["listeners"];
    if listeners.is_null() {
        *listeners = json!([]);
    }
    let listeners = listeners
        .as_array_mut()
        .ok_or_else(|| invalid("listeners must be a list"))?;
    if listeners
        .iter()
        .any(|listener| listener["name"] == "vela-lan")
    {
        return Err(invalid(
            "the profile already contains a listener named vela-lan",
        ));
    }
    listeners.push(json!({
        "name": "vela-lan",
        "type": "http",
        "listen": proxy.address.ip().to_string(),
        "port": proxy.address.port(),
        "users": [{"username": vela_domain::LanProxy::USERNAME, "password": proxy.password}]
    }));
    encode_yaml(&value)
}

pub fn remove_lan_listener(source: &str) -> Result<String, VelaError> {
    let mut value = yaml(source)?;
    if let Some(listeners) = value["listeners"].as_array_mut() {
        listeners.retain(|listener| listener["name"] != "vela-lan");
    }
    encode_yaml(&value)
}

pub fn merge(base: &mut Value, overlay: Value) {
    match (base, overlay) {
        (Value::Object(base), Value::Object(overlay)) => {
            for (key, value) in overlay {
                if let Some(old) = base.get_mut(&key) {
                    merge(old, value);
                } else {
                    base.insert(key, value);
                }
            }
        }
        (base, overlay) => *base = overlay,
    }
}

/// Compose YAML-only sources using the same order as the editor.
pub fn compose(
    base: &str,
    global: &str,
    profile: &str,
    injections: Value,
) -> Result<String, VelaError> {
    let documents = ProfileDocuments {
        base: base.into(),
        global_merge: global.into(),
        profile_merge: profile.into(),
        ..Default::default()
    };
    encode_yaml(&compose_documents(
        "",
        &documents,
        injections,
        &mut Vec::new(),
    )?)
}

pub fn parse_subscription_usage(header: &str) -> SubscriptionUsage {
    let mut usage = SubscriptionUsage::default();
    for item in header.split(';') {
        let Some((key, value)) = item.trim().split_once('=') else {
            continue;
        };
        let Ok(value) = value.trim().parse::<u64>() else {
            continue;
        };
        match key.trim() {
            "upload" => usage.upload = value,
            "download" => usage.download = value,
            "total" => usage.total = Some(value),
            "expire" => usage.expires_at = Some(value),
            _ => {}
        }
    }
    usage
}

pub struct DownloadedProfile {
    pub yaml: String,
    pub subscription: Option<SubscriptionUsage>,
}

pub async fn download_profile(source: &str) -> Result<DownloadedProfile, VelaError> {
    let path = Path::new(source);
    if path.is_absolute() {
        let metadata = tokio::fs::metadata(path).await.map_err(io)?;
        if metadata.len() > LIMIT as u64 {
            return Err(invalid("profile is too large"));
        }
        let mut bytes = Vec::new();
        use tokio::io::AsyncReadExt as _;
        tokio::fs::File::open(path)
            .await
            .map_err(io)?
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(io)?;
        if bytes.len() > LIMIT {
            return Err(invalid("profile is too large"));
        }
        return Ok(DownloadedProfile {
            yaml: String::from_utf8(bytes).map_err(|_| invalid("profile must be UTF-8"))?,
            subscription: None,
        });
    }
    let url = reqwest::Url::parse(source)
        .map_err(|_| invalid("provide an absolute local path or HTTP(S) subscription URL"))?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid(
            "subscription requires an HTTP(S) URL without embedded credentials",
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| VelaError::Transport)?;
    let mut response = client
        .get(url.clone())
        .header("User-Agent", vela_domain::USER_AGENT)
        .send()
        .await
        .map_err(|_| VelaError::Transport)?;
    // Some subscription servers negotiate their YAML format by client name.
    if response.status() == reqwest::StatusCode::NOT_ACCEPTABLE {
        response = client
            .get(url)
            .header("User-Agent", "ClashVergeRev/2.4")
            .send()
            .await
            .map_err(|_| VelaError::Transport)?;
    }
    if !response.status().is_success() {
        return Err(VelaError::SubscriptionHttp {
            status: response.status().as_u16(),
        });
    }
    let subscription = response
        .headers()
        .get("subscription-userinfo")
        .and_then(|h| h.to_str().ok())
        .map(parse_subscription_usage);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| VelaError::Transport)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(invalid("profile is too large"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(DownloadedProfile {
        yaml: String::from_utf8(bytes).map_err(|_| invalid("profile must be UTF-8"))?,
        subscription,
    })
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    profiles: Vec<Record>,
    selected: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    name: String,
    source: String,
    subscription: Option<SubscriptionUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verge_origin: Option<(PathBuf, String)>,
}

#[derive(Clone)]
pub struct ProfileRepository {
    root: PathBuf,
}

impl ProfileRepository {
    pub fn open(root: PathBuf) -> Result<Self, VelaError> {
        let root = if root.is_absolute() {
            root
        } else {
            std::env::current_dir().map_err(io)?.join(root)
        };
        ensure_destination(&root)?;
        fs::create_dir_all(root.join("profiles")).map_err(io)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn dashboard_placement(&self) -> Option<DashboardPlacement> {
        let bytes = fs::read(self.root.join("dashboard.json")).ok()?;
        serde_json::from_slice::<DashboardPlacement>(&bytes)
            .ok()
            .filter(|placement| placement.valid())
            .map(DashboardPlacement::normalized)
    }

    pub fn remember_dashboard(&self, placement: DashboardPlacement) -> Result<(), VelaError> {
        if !placement.valid() {
            return Err(invalid("invalid dashboard placement"));
        }
        let placement = placement.normalized();
        let data = serde_json::to_vec(&placement)
            .map_err(|_| invalid("cannot save dashboard placement"))?;
        write_atomic(&self.root.join("dashboard.json"), &data)
    }
    pub fn desktop_preferences(&self) -> DesktopPreferences {
        let path = self.root.join("desktop.json");
        [path.clone(), path.with_extension("json.bak")]
            .into_iter()
            .find_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
            .unwrap_or_default()
    }

    pub fn save_desktop_preferences(&self, settings: DesktopPreferences) -> Result<(), VelaError> {
        let data = serde_json::to_vec_pretty(&settings)
            .map_err(|_| invalid("cannot serialize desktop settings"))?;
        write_atomic(&self.root.join("desktop.json"), &data)
    }

    pub fn proxy_bypass_settings(&self) -> ProxyBypassSettings {
        let path = self.root.join("proxy-bypass.json");
        [path.clone(), path.with_extension("json.bak")]
            .into_iter()
            .find_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
            .unwrap_or_default()
    }

    pub fn save_proxy_bypass_settings(
        &self,
        settings: &ProxyBypassSettings,
    ) -> Result<(), VelaError> {
        let data = serde_json::to_vec_pretty(settings)
            .map_err(|_| invalid("cannot serialize proxy bypass settings"))?;
        write_atomic(&self.root.join("proxy-bypass.json"), &data)
    }

    pub fn network_automation(&self) -> NetworkAutomationSettings {
        let path = self.root.join("network-automation.json");
        [path.clone(), path.with_extension("json.bak")]
            .into_iter()
            .find_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
            .unwrap_or_default()
    }

    pub fn save_network_automation(
        &self,
        settings: &NetworkAutomationSettings,
    ) -> Result<(), VelaError> {
        let data = serde_json::to_vec_pretty(settings)
            .map_err(|_| invalid("cannot serialize network automation settings"))?;
        write_atomic(&self.root.join("network-automation.json"), &data)
    }
    pub fn core_preference(&self) -> CorePreference {
        fs::read(self.root.join("core.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_core_preference(&self, preference: &CorePreference) -> Result<(), VelaError> {
        let data = serde_json::to_vec_pretty(preference)
            .map_err(|_| invalid("cannot serialize core preference"))?;
        write_atomic(&self.root.join("core.json"), &data)
    }

    pub fn route_modules(&self) -> Vec<RouteModule> {
        fs::read(self.root.join("route-modules.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<RouteModule>>(&bytes).ok())
            .unwrap_or_default()
    }

    fn save_route_modules(&self, modules: &[RouteModule]) -> Result<(), VelaError> {
        let data = serde_json::to_vec_pretty(modules)
            .map_err(|_| invalid("cannot serialize route modules"))?;
        write_atomic(&self.root.join("route-modules.json"), &data)
    }

    /// Imports a Surge `.sgmodule`, Loon `.plugin`, Quantumult X, or Stash module into
    /// `<VELA_HOME>/mitm/` and registers it for automatic Concord injection.
    pub fn import_route_module(
        &self,
        name: String,
        source: Option<String>,
        content: String,
    ) -> Result<RouteModule, VelaError> {
        if content.trim().is_empty() {
            return Err(invalid("module content is empty"));
        }
        let mut parsed_name = String::new();
        let mut parsed_desc = String::new();
        for line in content.lines().take(32) {
            let trimmed = line.trim();
            if let Some(val) = trimmed.strip_prefix("#!name=") {
                parsed_name = val.trim().to_owned();
            } else if let Some(val) = trimmed.strip_prefix("#!desc=") {
                parsed_desc = val.trim().to_owned();
            }
        }
        let format = RouteModuleFormat::detect(source.as_deref().unwrap_or(&name), &content);
        let id = Uuid::new_v4().to_string();
        let file_name = format!("{id}.{}", format.extension());
        let mitm_dir = self.root.join("mitm");
        ensure_destination(&mitm_dir)?;
        fs::create_dir_all(&mitm_dir).map_err(io)?;
        write_atomic(&mitm_dir.join(&file_name), content.as_bytes())?;

        let final_name = if !name.trim().is_empty() {
            name.trim().to_owned()
        } else if !parsed_name.is_empty() {
            parsed_name
        } else {
            format!("{} Module", format.label())
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let module = RouteModule {
            id,
            name: final_name,
            description: parsed_desc,
            format,
            source,
            file_name,
            enabled: true,
            updated_at: now,
        };
        let mut modules = self.route_modules();
        modules.push(module.clone());
        self.save_route_modules(&modules)?;
        Ok(module)
    }

    pub fn toggle_route_module(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Vec<RouteModule>, VelaError> {
        let mut modules = self.route_modules();
        let entry = modules
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| invalid("unknown route module"))?;
        entry.enabled = enabled;
        self.save_route_modules(&modules)?;
        Ok(modules)
    }

    pub fn remove_route_module(&self, id: &str) -> Result<Vec<RouteModule>, VelaError> {
        let mut modules = self.route_modules();
        let Some(pos) = modules.iter().position(|m| m.id == id) else {
            return Err(invalid("unknown route module"));
        };
        let removed = modules.remove(pos);
        let file_path = self.root.join("mitm").join(&removed.file_name);
        if file_path.is_file() {
            let _ = fs::remove_file(file_path);
        }
        self.save_route_modules(&modules)?;
        Ok(modules)
    }

    fn inject_route_modules(&self, mut value: Value) -> Value {
        let enabled: Vec<RouteModule> = self
            .route_modules()
            .into_iter()
            .filter(|m| m.enabled && self.root.join("mitm").join(&m.file_name).is_file())
            .collect();
        if enabled.is_empty() {
            return value;
        }
        let Some(root) = value.as_object_mut() else {
            return value;
        };
        let mitm = root.entry("mitm").or_insert_with(|| serde_json::json!({}));
        if let Some(mitm_map) = mitm.as_object_mut() {
            mitm_map.insert("enable".into(), Value::Bool(true));
            let list = mitm_map
                .entry("modules")
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Some(arr) = list.as_array_mut() {
                for module in enabled {
                    let already = arr.iter().any(|item| {
                        item.get("name").and_then(Value::as_str) == Some(module.name.as_str())
                    });
                    if !already {
                        arr.push(serde_json::json!({
                            "name": module.name,
                            "path": module.file_name,
                            "enabled": true,
                        }));
                    }
                }
            }
        }
        value
    }
    pub fn proxy_journal(&self) -> Result<Option<Vec<u8>>, VelaError> {
        match fs::read(self.root.join("proxy-ownership.json")) {
            Ok(data) => Ok(Some(data)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io(error)),
        }
    }

    pub fn save_proxy_journal(&self, data: &[u8]) -> Result<(), VelaError> {
        write_atomic(&self.root.join("proxy-ownership.json"), data)
    }

    pub fn remove_proxy_journal(&self) -> Result<(), VelaError> {
        let path = self.root.join("proxy-ownership.json");
        ensure_destination(&path)?;
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io(error)),
        }
    }
    pub fn acquire_lock(&self) -> Result<fs::File, VelaError> {
        let path = self.root.join("instance.lock");
        ensure_destination(&path)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(io)?;
        file.try_lock().map_err(|error| match error {
            fs::TryLockError::WouldBlock => {
                VelaError::Unavailable("Vela is already using this data folder".into())
            }
            fs::TryLockError::Error(error) => io(error),
        })?;
        Ok(file)
    }
    pub fn controller_secret(&self) -> Result<String, VelaError> {
        let path = self.root.join("controller-secret");
        match fs::read_to_string(&path) {
            Ok(secret) => Ok(secret),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let secret = Uuid::new_v4().simple().to_string();
                write_atomic(&path, secret.as_bytes())?;
                Ok(secret)
            }
            Err(e) => Err(io(e)),
        }
    }
    pub fn runtime_payload(&self) -> Result<Option<String>, VelaError> {
        match fs::read_to_string(self.root.join("runtime-config.yaml")) {
            Ok(source) => Ok(Some(source)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(e)),
        }
    }
    fn index(&self) -> Result<Index, VelaError> {
        match fs::read(self.root.join("profiles.json")) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|_| invalid("invalid profile index"))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
            Err(e) => Err(io(e)),
        }
    }

    /// Repair the primary index on startup while holding the data directory lock.
    pub fn recover_index(&self) -> Result<bool, VelaError> {
        let path = self.root.join("profiles.json");
        let primary = match fs::read(&path) {
            Ok(bytes) if serde_json::from_slice::<Index>(&bytes).is_ok() => return Ok(false),
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(io(error)),
        };
        let backup = match fs::read(path.with_extension("json.bak")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && primary.is_none() => {
                return Ok(false);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid("the profile index is damaged and has no backup"));
            }
            Err(error) => return Err(io(error)),
        };
        let index = serde_json::from_slice::<Index>(&backup)
            .map_err(|_| invalid("the profile index and its backup are both invalid"))?;
        let mut ids = std::collections::HashSet::new();
        for profile in &index.profiles {
            let source = self.profile_path(&profile.id, "yaml")?;
            if !ids.insert(&profile.id) || !source.is_file() {
                return Err(invalid(
                    "the profile index backup references missing or duplicate profiles",
                ));
            }
        }
        if index.selected.as_ref().is_some_and(|id| !ids.contains(id)) {
            return Err(invalid(
                "the profile index backup has no record for its active profile",
            ));
        }
        ensure_destination(&path)?;
        if let Some(primary) = primary {
            let corrupt = self
                .root
                .join(format!("profiles.corrupt-{}.json", Uuid::new_v4()));
            write_atomic(&corrupt, &primary)?;
        }
        // Replacing the primary directly preserves the usable backup.
        replace(&path, &backup)?;
        Ok(true)
    }
    fn save(&self, index: &Index) -> Result<(), VelaError> {
        write_atomic(
            &self.root.join("profiles.json"),
            &serde_json::to_vec_pretty(index)
                .map_err(|_| invalid("cannot serialize profile index"))?,
        )
    }
    fn profile_path(&self, id: &str, extension: &str) -> Result<PathBuf, VelaError> {
        Uuid::parse_str(id).map_err(|_| invalid("invalid profile ID"))?;
        Ok(self.root.join("profiles").join(format!("{id}.{extension}")))
    }
    pub fn snapshot(&self) -> Result<ProfileSnapshot, VelaError> {
        let index = self.index()?;
        Ok(ProfileSnapshot {
            selected: index.selected,
            profiles: index
                .profiles
                .into_iter()
                .map(|p| Profile {
                    id: p.id,
                    name: p.name,
                    subscription: p.subscription,
                    refreshable: reqwest::Url::parse(&p.source)
                        .is_ok_and(|url| matches!(url.scheme(), "http" | "https")),
                    source: reqwest::Url::parse(&p.source)
                        .ok()
                        .and_then(|u| u.host_str().map(String::from))
                        .unwrap_or_else(|| "Local".into()),
                })
                .collect(),
        })
    }
    pub fn import(
        &self,
        name: String,
        source: String,
        data: DownloadedProfile,
    ) -> Result<String, VelaError> {
        yaml(&data.yaml)?;
        let id = Uuid::new_v4().to_string();
        write_atomic(&self.profile_path(&id, "yaml")?, data.yaml.as_bytes())?;
        let mut index = self.index()?;
        index.profiles.push(Record {
            id: id.clone(),
            name: if name.trim().is_empty() {
                "Profile".into()
            } else {
                name
            },
            source,
            subscription: data.subscription,
            verge_origin: None,
        });
        self.save(&index)?;
        Ok(id)
    }
    pub fn effective(&self, id: &str, injections: Value) -> Result<String, VelaError> {
        let name = self.profile_name(id)?;
        let documents = self.documents(id, None)?;
        let composed = compose_documents(&name, &documents, injections, &mut Vec::new())?;
        encode_yaml(&self.inject_route_modules(composed))
    }
    pub fn export_effective(&self, id: &str) -> Result<String, VelaError> {
        let name = self.profile_name(id)?;
        let documents = self.documents(id, None)?;
        let value = compose_documents(&name, &documents, serde_json::json!({}), &mut Vec::new())?;
        crate::effective_preview(self.inject_route_modules(value))
    }
    pub fn effective_without_profile_overrides(
        &self,
        id: &str,
        injections: Value,
    ) -> Result<String, VelaError> {
        let name = self.profile_name(id)?;
        let mut documents = self.documents(id, None)?;
        documents.profile_merge.clear();
        documents.profile_script.clear();
        let composed = compose_documents(&name, &documents, injections, &mut Vec::new())?;
        encode_yaml(&self.inject_route_modules(composed))
    }
    pub fn reset_profile_overrides(&self, id: &str) -> Result<(), VelaError> {
        self.profile_name(id)?;
        for document in [
            ProfileDocument::ProfileMerge,
            ProfileDocument::ProfileScript,
        ] {
            write_atomic(&self.document_path(id, document)?, b"")?;
        }
        Ok(())
    }
    pub fn effective_with_base(
        &self,
        id: &str,
        base: &str,
        injections: Value,
    ) -> Result<String, VelaError> {
        let name = self.profile_name(id)?;
        let documents = self.documents(id, Some(base))?;
        let composed = compose_documents(&name, &documents, injections, &mut Vec::new())?;
        encode_yaml(&self.inject_route_modules(composed))
    }
    fn profile_name(&self, id: &str) -> Result<String, VelaError> {
        self.index()?
            .profiles
            .into_iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.name)
            .ok_or_else(|| invalid("unknown profile"))
    }
    fn document_path(&self, id: &str, document: ProfileDocument) -> Result<PathBuf, VelaError> {
        match document {
            ProfileDocument::Base => self.profile_path(id, "yaml"),
            ProfileDocument::GlobalMerge => Ok(self.root.join("global-merge.yaml")),
            ProfileDocument::ProfileMerge => self.profile_path(id, "merge.yaml"),
            ProfileDocument::GlobalScript => Ok(self.root.join("global.js")),
            ProfileDocument::ProfileScript => self.profile_path(id, "js"),
            ProfileDocument::LocalHosts => Ok(self.root.join("hosts.yaml")),
        }
    }
    fn read_document(&self, id: &str, document: ProfileDocument) -> Result<String, VelaError> {
        let path = self.document_path(id, document)?;
        match fs::read_to_string(path) {
            Ok(source) => Ok(source),
            Err(error)
                if document != ProfileDocument::Base
                    && error.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(String::new())
            }
            Err(error) => Err(io(error)),
        }
    }
    fn documents(&self, id: &str, base: Option<&str>) -> Result<ProfileDocuments, VelaError> {
        let mut documents = ProfileDocuments::default();
        for document in ProfileDocument::ALL {
            documents[document] = match (document, base) {
                (ProfileDocument::Base, Some(source)) => source.to_owned(),
                _ => self.read_document(id, document)?,
            };
        }
        Ok(documents)
    }
    pub fn editor_workspace(&self, id: &str) -> Result<ProfileWorkspace, VelaError> {
        Ok(ProfileWorkspace {
            id: id.to_owned(),
            name: self.profile_name(id)?,
            documents: self.documents(id, None)?,
            effective: None,
            effective_hosts: None,
            diagnostics: Vec::new(),
        })
    }
    /// Compare the saved revision again after validation and immediately before writing.
    pub fn persist_edit(&self, edit: &ProfileEdit) -> Result<(), VelaError> {
        self.profile_name(&edit.id)?;
        if self.read_document(&edit.id, edit.document)? != edit.previous {
            return Err(VelaError::Unavailable(
                "profile source changed; reopen it to get the latest text".into(),
            ));
        }
        write_atomic(
            &self.document_path(&edit.id, edit.document)?,
            edit.source.as_bytes(),
        )
    }
    pub fn select(&self, id: &str) -> Result<(), VelaError> {
        let mut index = self.index()?;
        if !index.profiles.iter().any(|p| p.id == id) {
            return Err(invalid("unknown profile"));
        }
        index.selected = Some(id.into());
        self.save(&index)
    }
    pub fn subscription_url(&self, id: &str) -> Result<String, VelaError> {
        let record = self
            .index()?
            .profiles
            .into_iter()
            .find(|profile| profile.id == id)
            .ok_or_else(|| invalid("unknown profile"))?;
        if !reqwest::Url::parse(&record.source)
            .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        {
            return Err(invalid("profile has no subscription URL"));
        }
        Ok(record.source)
    }
    pub fn replace_subscription(
        &self,
        id: &str,
        data: DownloadedProfile,
    ) -> Result<ProfileSnapshot, VelaError> {
        yaml(&data.yaml)?;
        let mut index = self.index()?;
        let profile = index
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id)
            .ok_or_else(|| invalid("unknown profile"))?;
        let path = self.profile_path(id, "yaml")?;
        let previous = fs::read(&path).map_err(io)?;
        write_atomic(&path, data.yaml.as_bytes())?;
        profile.subscription = data.subscription;
        if let Err(error) = self.save(&index) {
            replace(&path, &previous)?;
            return Err(error);
        }
        self.snapshot()
    }
    pub fn rename(&self, id: &str, name: &str) -> Result<ProfileSnapshot, VelaError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(invalid("profile name must have 1 to 100 characters"));
        }
        let mut index = self.index()?;
        let profile = index
            .profiles
            .iter_mut()
            .find(|profile| profile.id == id)
            .ok_or_else(|| invalid("unknown profile"))?;
        profile.name = name.into();
        self.save(&index)?;
        self.snapshot()
    }
    pub fn remove_inactive(&self, id: &str) -> Result<ProfileSnapshot, VelaError> {
        let mut index = self.index()?;
        if index.selected.as_deref() == Some(id) {
            return Err(invalid("activate another profile before removing this one"));
        }
        index.profiles.retain(|profile| profile.id != id);
        // Source files remain recoverable through the previous index backup.
        self.save(&index)?;
        self.snapshot()
    }
    pub fn write_candidate(&self, payload: &str) -> Result<PathBuf, VelaError> {
        let path = self.root.join("candidate-config.yaml");
        write_atomic(&path, payload.as_bytes())?;
        Ok(path)
    }
    pub fn commit_runtime(&self, payload: &str) -> Result<(), VelaError> {
        write_atomic(&self.root.join("runtime-config.yaml"), payload.as_bytes())
    }
    pub fn restore_runtime(&self, payload: Option<&str>) -> Result<(), VelaError> {
        let path = self.root.join("runtime-config.yaml");
        ensure_destination(&path)?;
        if let Some(payload) = payload {
            return replace(&path, payload.as_bytes());
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io(error)),
        }
    }
}

pub const DIRECT_PROFILE: &str = "mixed-port: 7890\nmode: rule\nlog-level: info\nallow-lan: false\ndns:\n  enable: false\nproxy-groups:\n  - name: Proxy\n    type: select\n    proxies: [DIRECT, REJECT]\nrules:\n  - MATCH,Proxy\n";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn merge_order_anchors_sequences_and_injections() -> Result<(), VelaError> {
        let base = "dns: {enable: true, nameserver: [1.1.1.1]}\nmixed-port: 7890\n";
        let result = compose(
            base,
            "dns: {nameserver: [8.8.8.8]}",
            "mode: global",
            json!({"mode":"rule"}),
        )?;
        let value = yaml(&result)?;
        assert_eq!(value["dns"]["enable"], true);
        assert_eq!(value["dns"]["nameserver"], json!(["8.8.8.8"]));
        assert_eq!(value["mode"], "rule");
        assert!(compose("- invalid", "", "", json!({})).is_err());
        assert!(compose("mixed-port: 70000", "", "", json!({})).is_err());
        let anchor = yaml("defaults: &dns {enable: true}\ndns: {<<: *dns}\n")?;
        assert_eq!(anchor["dns"]["enable"], true);
        Ok(())
    }
    #[test]
    fn usage_parser_tolerates_unknown_and_invalid_fields() {
        assert_eq!(
            parse_subscription_usage("upload=1; download=2; total=100; expire=200; unknown=3"),
            SubscriptionUsage {
                upload: 1,
                download: 2,
                total: Some(100),
                expires_at: Some(200)
            }
        );
        assert_eq!(
            parse_subscription_usage("upload=oops; total=-1"),
            SubscriptionUsage::default()
        );
    }
    #[tokio::test]
    async fn retries_subscription_when_server_requires_a_clash_client()
    -> Result<(), Box<dyn std::error::Error>> {
        use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/subscription", listener.local_addr()?);
        let server = tokio::spawn(async move {
            for (agent, response) in [
                (
                    vela_domain::USER_AGENT,
                    "HTTP/1.1 406 Not Acceptable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                ),
                (
                    "ClashVergeRev/2.4",
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nSubscription-Userinfo: total=1024\r\nContent-Length: 9\r\n\r\nrules: []",
                ),
            ] {
                let (mut stream, _) = listener.accept().await?;
                let mut lines = BufReader::new(&mut stream).lines();
                let mut sent_agent = None;
                while let Some(line) = lines.next_line().await? {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("User-Agent")
                    {
                        sent_agent = Some(value.trim().to_owned());
                    }
                }
                assert_eq!(sent_agent.as_deref(), Some(agent));
                stream.write_all(response.as_bytes()).await?;
            }
            Ok::<_, std::io::Error>(())
        });
        let downloaded =
            tokio::time::timeout(Duration::from_secs(5), download_profile(&url)).await??;
        server.await??;
        assert_eq!(downloaded.yaml, "rules: []");
        assert_eq!(
            downloaded.subscription.and_then(|usage| usage.total),
            Some(1024)
        );
        Ok(())
    }
    #[test]
    fn repository_is_atomic_private_and_cannot_traverse() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let repository = ProfileRepository::open(dir.path().join("vela"))?;
        let id = repository.import(
            "Test".into(),
            "https://example.com/sub?token=private".into(),
            DownloadedProfile {
                yaml: DIRECT_PROFILE.into(),
                subscription: None,
            },
        )?;
        assert_eq!(repository.snapshot()?.profiles[0].source, "example.com");
        repository.select(&id)?;
        assert_eq!(repository.snapshot()?.selected, Some(id));
        repository.commit_runtime("first")?;
        repository.commit_runtime("second")?;
        assert_eq!(
            fs::read_to_string(repository.root.join("runtime-config.yaml.bak"))?,
            "first"
        );
        assert_eq!(
            fs::read_to_string(repository.root.join("runtime-config.yaml"))?,
            "second"
        );
        assert!(repository.effective("../../outside", json!({})).is_err());
        assert!(ProfileRepository::open(dir.path().join("clash-verge-rev")).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(repository.root.join("runtime-config.yaml"))?
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            let protected = dir.path().join("clash-verge-rev");
            fs::create_dir(&protected)?;
            let link = dir.path().join("linked-profiles");
            std::os::unix::fs::symlink(&protected, &link)?;
            assert!(write_atomic(&link.join("new.yaml"), b"do not write").is_err());
            assert_eq!(fs::read_dir(&protected)?.count(), 0);
        }
        Ok(())
    }

    #[test]
    fn invalid_index_backup_is_never_written_over_the_primary()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let repository = ProfileRepository::open(dir.path().join("vela"))?;
        let _lock = repository.acquire_lock()?;
        let path = repository.root.join("profiles.json");
        fs::write(&path, b"incomplete json")?;
        assert!(repository.recover_index().is_err());
        let backup = path.with_extension("json.bak");
        let id = Uuid::new_v4().to_string();
        let index = json!({"profiles": [{"id": id, "name": "Missing", "source": "builtin", "subscription": null}], "selected": id});
        fs::write(backup, serde_json::to_vec(&index)?)?;
        assert!(repository.recover_index().is_err());
        assert_eq!(fs::read(&path)?, b"incomplete json");
        Ok(())
    }

    #[test]
    fn route_modules_import_toggle_inject_and_remove() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let repository = ProfileRepository::open(dir.path().join("vela"))?;
        let id = repository.import(
            "Base".into(),
            "builtin".into(),
            DownloadedProfile {
                yaml: DIRECT_PROFILE.into(),
                subscription: None,
            },
        )?;
        repository.select(&id)?;
        let module = repository.import_route_module(
            String::new(),
            Some("https://example.com/adblock.sgmodule".into()),
            "#!name=AdGuard Rules\n#!desc=Blocks ads via Surge module\n\n[Rule]\nDOMAIN-SUFFIX,ads.test,REJECT\n".into(),
        )?;
        assert_eq!(module.name, "AdGuard Rules");
        assert_eq!(module.description, "Blocks ads via Surge module");
        assert_eq!(module.format, vela_domain::RouteModuleFormat::Sgmodule);
        assert!(module.enabled);
        let stored_path = repository.root.join("mitm").join(&module.file_name);
        assert!(stored_path.is_file());

        let effective = repository.effective(&id, json!({}))?;
        let decoded = crate::decode_yaml(&effective)?;
        assert_eq!(decoded["mitm"]["enable"], json!(true));
        let modules = decoded["mitm"]["modules"]
            .as_array()
            .ok_or("missing mitm.modules")?;
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0]["name"], json!("AdGuard Rules"));
        assert_eq!(modules[0]["enabled"], json!(true));

        let updated = repository.toggle_route_module(&module.id, false)?;
        assert!(!updated[0].enabled);
        let effective_off = repository.effective(&id, json!({}))?;
        let decoded_off = crate::decode_yaml(&effective_off)?;
        assert!(decoded_off.get("mitm").is_none());

        let remaining = repository.remove_route_module(&module.id)?;
        assert!(remaining.is_empty());
        assert!(!stored_path.exists());
        Ok(())
    }
}
