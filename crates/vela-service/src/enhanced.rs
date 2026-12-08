use clash_verge_service_ipc::{
    self as ipc, CoreAvailability, CoreRequirement, OwnerCredentials, OwnerIdentity,
    OwnerSessionProof, RemoteProvider, RuntimeAsset, RuntimeBundle, ServiceErrorCode,
    StageRuntimeOutcome, StartClashRequest, management,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use vela_domain::VelaError;

const CORE_NAME: &str = "verge-mihomo";
pub const SESSION_FILE: &str = "enhanced-session.json";

pub struct Service {
    credentials: OwnerCredentials,
    core: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub struct Session {
    credentials: OwnerCredentials,
    token: String,
    generation: Option<u64>,
    core: PathBuf,
}

fn service_error(message: &str) -> VelaError {
    VelaError::Unavailable(message.into())
}

fn bundled_resource(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let resource = executable.parent()?.join("../Resources").join(name);
    resource.is_file().then_some(resource)
}

pub fn available() -> bool {
    ipc::is_ipc_path_exists() || bundled_resource("clash-verge-service-install").is_some()
}

impl Service {
    /// Obtain administrator approval while the ordinary sidecar remains alive.
    pub async fn prepare(home: &Path) -> Result<Self, VelaError> {
        let home = tokio::fs::canonicalize(home)
            .await
            .map_err(|_| service_error("Vela’s data directory is unavailable"))?;
        let metadata = tokio::fs::metadata(&home)
            .await
            .map_err(|_| service_error("Vela’s data directory is unavailable"))?;
        let credentials = OwnerCredentials {
            identity: OwnerIdentity::Unix {
                uid: metadata.uid(),
                gid: metadata.gid(),
            },
            app_data_dir: home.to_string_lossy().into_owned(),
            token: None,
        };
        let marker =
            Path::new("/Library/LaunchDaemons").join(format!("{}.plist", ipc::MACOS_SERVICE_ID));
        if !ipc::is_ipc_path_exists() && !tokio::fs::try_exists(marker).await.unwrap_or(true) {
            let gid = metadata.gid();
            tokio::task::spawn_blocking(move || {
                let missing = || service_error("Install Vela.app in Applications to use Enhanced Mode");
                let installer = bundled_resource("clash-verge-service-install").ok_or_else(missing)?;
                let path = bundled_resource("mihomo").ok_or_else(missing)?;
                let core = management::CoreSource { name: CORE_NAME.into(), path };
                management::install(&installer, &[core], false, Some(gid),
                    "Allow Vela to install the privileged network service for Enhanced Mode.")
                    .map_err(|_| service_error("Enhanced Mode installation did not complete. Approve the macOS authorization prompt to continue."))
            }).await.map_err(|_| service_error("Could not open the Enhanced Mode installer"))??;
        }

        let requirements = [CoreRequirement {
            name: CORE_NAME.into(),
            sha256: None,
        }];
        let version = ipc::get_version()
            .await
            .map_err(|_| service_error("The privileged service is unavailable"))?;
        if !version.data.is_some_and(|info| {
            info.supports_client(
                ipc::ProtocolVersion::current(),
                ipc::MIN_REQUIRED_SERVICE_REVISION,
            )
        }) {
            return Err(service_error(
                "The installed Clash Verge Service must be compatible with protocol 2.8.2",
            ));
        }
        let installation = ipc::inspect_installation(&requirements).await
            .map_err(|_| service_error("The installed Clash Verge Service must be ready and compatible with protocol 2.8.2"))?;
        if installation.core_busy {
            return Err(service_error(
                "Another app is using the privileged core. Stop it before enabling Enhanced Mode in Vela.",
            ));
        }
        if !installation
            .cores
            .iter()
            .any(|core| core.name == CORE_NAME && core.availability == CoreAvailability::Ready)
        {
            return Err(service_error(
                "The installed privileged service has no approved stable Mihomo core",
            ));
        }
        let paths = ipc::service_paths()
            .map_err(|_| service_error("The privileged core directory is unavailable"))?;
        Ok(Self {
            credentials,
            core: paths.core_dir().join(CORE_NAME),
        })
    }

    pub fn session(self) -> Session {
        Session {
            credentials: self.credentials,
            token: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
            generation: None,
            core: self.core,
        }
    }
}

impl Session {
    pub async fn start(&mut self, config: Value) -> Result<(), VelaError> {
        let request = StartClashRequest {
            runtime: bundle(&self.credentials, &self.core, config)?,
            proposed_session_token: self.token.clone(),
            macos_proxy: None,
        };
        let result = ipc::start_clash(&self.credentials, &request)
            .await
            .map_err(|_| service_error("Could not start the privileged Mihomo core"))?;
        let started = result
            .data
            .filter(|_| result.code == 0)
            .ok_or_else(|| service_error("The privileged service refused to start Mihomo"))?;
        self.generation = Some(started.session.generation);
        Ok(())
    }

    pub fn endpoint(&self) -> PathBuf {
        ipc::mihomo_ipc_path(&self.credentials.identity).into()
    }

    pub async fn stop(&self) -> Result<(), VelaError> {
        let generation = if let Some(generation) = self.generation {
            generation
        } else {
            // A launch interrupted before it returned may still have set a generation.
            let response = ipc::get_status(&self.credentials)
                .await
                .map_err(|_| service_error("Could not recover the Enhanced Mode session"))?;
            let status = response
                .data
                .filter(|_| response.code == 0)
                .ok_or_else(|| service_error("Could not inspect the Enhanced Mode session"))?;
            if !status.desired_core_should_be_running && !status.is_active {
                return Ok(());
            }
            status
                .active_generation
                .unwrap_or(status.desired_generation)
        };
        let proof = OwnerSessionProof {
            generation,
            token: self.token.clone(),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            ipc::stop_clash(&self.credentials, &proof),
        )
        .await
        .map_err(|_| service_error("Stopping Enhanced Mode timed out"))?
        .map_err(|_| service_error("The privileged service did not acknowledge shutdown"))?;
        if result.code == 0
            || [
                ServiceErrorCode::NotActive as u16,
                ServiceErrorCode::StaleOwnerSession as u16,
            ]
            .contains(&result.code)
        {
            Ok(())
        } else {
            Err(service_error(
                "The privileged service could not stop the Enhanced Mode session",
            ))
        }
    }

    pub async fn stage(&self, config: Value) -> Result<String, VelaError> {
        let bundle = bundle(&self.credentials, &self.core, config)?;
        let generation = self
            .generation
            .ok_or_else(|| service_error("Enhanced Mode is not ready"))?;
        let proof = OwnerSessionProof {
            generation,
            token: self.token.clone(),
        };
        let result = ipc::stage_runtime(&self.credentials, &proof, &bundle)
            .await
            .map_err(|_| service_error("Unable to stage changes in the privileged service"))?;
        match result.data.filter(|_| result.code == 0) {
            Some(StageRuntimeOutcome::Staged { config_path }) => Ok(config_path),
            _ => Err(service_error(
                "Apply this configuration with Enhanced Mode turned off",
            )),
        }
    }
}

fn bundle(
    credentials: &OwnerCredentials,
    core: &Path,
    mut config: Value,
) -> Result<RuntimeBundle, VelaError> {
    // The privileged service assigns its own owner-only controller socket.
    for key in [
        "external-controller",
        "external-controller-tls",
        "external-controller-unix",
        "external-controller-pipe",
        "external-ui",
        "external-ui-url",
    ] {
        if let Some(map) = config.as_object_mut() {
            map.remove(key);
        }
    }
    let home = Path::new(&credentials.app_data_dir);
    let mut assets = Vec::new();
    let mut remote_providers = Vec::new();
    for (key, prefix) in [("proxy-providers", "proxy"), ("rule-providers", "rule")] {
        if let Some(providers) = config.get_mut(key).and_then(Value::as_object_mut) {
            for (index, provider) in providers.values_mut().enumerate() {
                let destination = format!("providers/{prefix}-{index}.yaml");
                match provider["type"].as_str() {
                    Some("http") => {
                        let url = provider["url"]
                            .as_str()
                            .ok_or_else(|| service_error("A remote provider needs an HTTP(S) URL"))?
                            .to_owned();
                        remote_providers.push(RemoteProvider {
                            destination: destination.clone(),
                            url,
                        });
                        provider["path"] = json!(destination);
                    }
                    Some("file") => {
                        let source = provider["path"]
                            .as_str()
                            .ok_or_else(|| service_error("A local provider needs a file path"))?;
                        assets.push(RuntimeAsset {
                            source: home.join(source).to_string_lossy().into_owned(),
                            destination: destination.clone(),
                        });
                        provider["path"] = json!(destination);
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(RuntimeBundle {
        yaml: serde_json::to_string(&config)
            .map_err(|_| service_error("The Enhanced Mode configuration could not be encoded"))?,
        assets,
        remote_providers,
        core_path: core.to_string_lossy().into_owned(),
    })
}
