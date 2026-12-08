use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::Read as _, time::Duration};
use vela_domain::{CoreChannel, VelaError};

const API: &str = "https://api.github.com/repos/MetaCubeX/mihomo/releases";
const MAX_METADATA: usize = 4 * 1024 * 1024;
const MAX_ARCHIVE: usize = 64 * 1024 * 1024;
const MAX_BINARY: usize = 128 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    size: u64,
    browser_download_url: String,
}

pub struct CoreDownload {
    archive: Vec<u8>,
    pub digest: String,
}

impl CoreDownload {
    pub fn executable(&self) -> Result<Vec<u8>, VelaError> {
        let mut binary = Vec::new();
        GzDecoder::new(self.archive.as_slice())
            .take(MAX_BINARY as u64 + 1)
            .read_to_end(&mut binary)
            .map_err(|_| VelaError::Response)?;
        if binary.is_empty() || binary.len() > MAX_BINARY {
            return Err(VelaError::Response);
        }
        Ok(binary)
    }
}

pub async fn download_core(channel: CoreChannel) -> Result<CoreDownload, VelaError> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-amd64-compatible",
        _ => {
            return Err(VelaError::Unavailable(
                "Online core downloads are available on macOS".into(),
            ));
        }
    };
    let (route, version_prefix) = match channel {
        CoreChannel::Release => ("latest", "v"),
        CoreChannel::Alpha => ("tags/Prerelease-Alpha", "alpha-"),
    };
    let client = reqwest::Client::builder()
        .user_agent(vela_domain::USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| VelaError::Transport)?;
    let metadata = fetch(&client, &format!("{API}/{route}"), MAX_METADATA).await?;
    let release: Release = serde_json::from_slice(&metadata).map_err(|_| VelaError::Response)?;
    let prefix = format!("mihomo-{platform}-{version_prefix}");
    let asset = release
        .assets
        .into_iter()
        .find(|asset| asset.name.starts_with(&prefix) && asset.name.ends_with(".gz"))
        .ok_or_else(|| VelaError::Unavailable("No Mihomo build matches this Mac".into()))?;
    let digest = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| {
            VelaError::Unavailable("GitHub did not publish a SHA-256 for this core".into())
        })?;
    if asset.size == 0
        || asset.size > MAX_ARCHIVE as u64
        || !asset
            .browser_download_url
            .starts_with("https://github.com/MetaCubeX/mihomo/releases/download/")
    {
        return Err(VelaError::Response);
    }
    let archive = fetch(&client, &asset.browser_download_url, MAX_ARCHIVE).await?;
    verify_download(&archive, asset.size, digest)?;
    Ok(CoreDownload {
        archive,
        digest: digest.to_ascii_lowercase(),
    })
}

fn verify_download(archive: &[u8], expected_size: u64, digest: &str) -> Result<(), VelaError> {
    if archive.len() as u64 != expected_size
        || !format!("{:x}", Sha256::digest(archive)).eq_ignore_ascii_case(digest)
    {
        return Err(VelaError::Unavailable(
            "Mihomo archive failed its SHA-256 verification".into(),
        ));
    }
    Ok(())
}

async fn fetch(client: &reqwest::Client, url: &str, limit: usize) -> Result<Vec<u8>, VelaError> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| VelaError::Transport)?;
    if !response.status().is_success() {
        return Err(VelaError::Controller {
            status: response.status().as_u16(),
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| VelaError::Transport)? {
        if bytes.len() + chunk.len() > limit {
            return Err(VelaError::Response);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_changed_archives() -> Result<(), VelaError> {
        let archive = b"vela";
        let digest = format!("{:x}", Sha256::digest(archive));
        verify_download(archive, 4, &digest)?;
        assert!(verify_download(b"xxxx", 4, &digest).is_err());
        assert!(verify_download(archive, 5, &digest).is_err());
        Ok(())
    }
}
