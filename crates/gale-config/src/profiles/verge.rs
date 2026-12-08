use super::{LIMIT, ProfileRepository, Record, invalid, io, write_atomic, yaml};
use crate::{encode_yaml, merge};
use gale_domain::{GaleError, ProfileMigration, SubscriptionUsage};
use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read as _,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

#[derive(Deserialize)]
struct VergeIndex {
    current: Option<String>,
    items: Option<Vec<VergeItem>>,
}

#[derive(Deserialize)]
struct VergeItem {
    uid: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    file: Option<String>,
    name: Option<String>,
    url: Option<String>,
    option: Option<VergeOptions>,
    extra: Option<VergeUsage>,
}

#[derive(Deserialize)]
struct VergeOptions {
    merge: Option<String>,
    script: Option<String>,
    rules: Option<String>,
    proxies: Option<String>,
    groups: Option<String>,
}

#[derive(Deserialize)]
struct VergeUsage {
    upload: Option<u64>,
    download: Option<u64>,
    total: Option<u64>,
    expire: Option<u64>,
}

fn default_source() -> Option<PathBuf> {
    let package = "io.github.clash-verge-rev.clash-verge-rev";
    #[cfg(target_os = "macos")]
    let root = std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support"));
    #[cfg(target_os = "windows")]
    let root = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let root = None::<PathBuf>;
    root.map(|root| root.join(package))
}

// Read only regular files beneath the selected source. Do not follow references
// to local files outside the Clash Verge Rev profile directory.
fn read(root: &Path, name: &str) -> Result<String, GaleError> {
    let path = Path::new(name);
    if !matches!(path.components().next(), Some(Component::Normal(_)))
        || path.components().count() != 1
    {
        return Err(invalid("invalid Clash Verge Rev file reference"));
    }
    let path = fs::canonicalize(root.join(path)).map_err(io)?;
    if !path.starts_with(root) || !fs::metadata(&path).map_err(io)?.is_file() {
        return Err(invalid("invalid Clash Verge Rev file reference"));
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .map_err(io)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() > LIMIT {
        return Err(invalid("Clash Verge Rev file is too large"));
    }
    String::from_utf8(bytes).map_err(|_| invalid("Clash Verge Rev file must be UTF-8"))
}

fn companion(
    root: &Path,
    items: &HashMap<&str, &VergeItem>,
    uid: &str,
    kind: &str,
) -> Result<Option<String>, GaleError> {
    items
        .get(uid)
        .filter(|item| item.kind.as_deref() == Some(kind))
        .and_then(|item| item.file.as_deref())
        .map(|file| read(root, file))
        .transpose()
}

fn combine_scripts(global: Option<String>, local: Option<String>) -> Option<String> {
    match (global, local) {
        (Some(global), Some(local)) => Some(format!(
            "const vergeGlobal = (() => {{\n{global}\nreturn main;\n}})();
const vergeProfile = (() => {{\n{local}\nreturn main;\n}})();
function main(config, name) {{
    const updated = vergeGlobal(config, name);
    return vergeProfile(updated ?? config, name);
}}
"
        )),
        (script, None) | (None, script) => script,
    }
}

fn profile_override(
    root: &Path,
    items: &HashMap<&str, &VergeItem>,
    uid: Option<&str>,
    global_uid: &str,
    kind: &str,
) -> Result<Option<String>, GaleError> {
    match uid.filter(|uid| *uid != global_uid) {
        Some(uid) => companion(root, items, uid, kind),
        None => Ok(None),
    }
}

fn needs_list_review(
    root: &Path,
    items: &HashMap<&str, &VergeItem>,
    options: Option<&VergeOptions>,
) -> bool {
    [
        (
            options.and_then(|o| o.rules.as_deref()).unwrap_or("Rules"),
            "rules",
        ),
        (
            options
                .and_then(|o| o.proxies.as_deref())
                .unwrap_or("Proxies"),
            "proxies",
        ),
        (
            options
                .and_then(|o| o.groups.as_deref())
                .unwrap_or("Groups"),
            "groups",
        ),
    ]
    .into_iter()
    .any(|(uid, kind)| match companion(root, items, uid, kind) {
        Ok(Some(source)) => yaml(&source).map_or(true, |value| {
            value.as_object().is_some_and(|map| {
                map.values()
                    .any(|value| !value.as_array().is_some_and(Vec::is_empty))
            })
        }),
        Ok(None) => false,
        Err(_) => true,
    })
}

impl ProfileRepository {
    /// Copy cached profiles and supported overrides in one index update. Existing
    /// Gale profiles, their active selection, and all source files are untouched.
    pub fn import_verge(&self, source: Option<PathBuf>) -> Result<ProfileMigration, GaleError> {
        let source = source
            .or_else(default_source)
            .ok_or_else(|| GaleError::Unavailable("Choose a Clash Verge Rev data folder".into()))?;
        let source = fs::canonicalize(source)
            .map_err(|_| invalid("Clash Verge Rev data folder was not found"))?;
        let manifest = read(&source, "profiles.yaml")
            .map_err(|_| invalid("The selected folder has no readable profiles.yaml"))?;
        let manifest: VergeIndex = serde_saphyr::from_str(&manifest)
            .map_err(|_| invalid("Invalid Clash Verge Rev profiles.yaml"))?;
        let root = fs::canonicalize(source.join("profiles")).map_err(io)?;
        if !root.starts_with(&source) {
            return Err(invalid(
                "Clash Verge Rev profiles folder points outside the source",
            ));
        }
        let items = manifest.items.unwrap_or_default();
        let by_id: HashMap<_, _> = items
            .iter()
            .filter_map(|item| Some((item.uid.as_deref()?, item)))
            .collect();
        let global_merge = companion(&root, &by_id, "Merge", "merge")?
            .map(|source| yaml(&source))
            .transpose()?;
        let global_script = companion(&root, &by_id, "Script", "script")?;
        let mut index = self.index()?;
        let mut report = ProfileMigration::default();
        for item in items
            .iter()
            .filter(|item| matches!(item.kind.as_deref(), Some("local" | "remote")))
        {
            let Some((uid, file)) = item.uid.as_deref().zip(item.file.as_deref()) else {
                report.skipped += 1;
                continue;
            };
            let name = item
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("Clash Verge Rev");
            if manifest.current.as_deref() == Some(uid) {
                report.previous_active_name = Some(name.into());
            }
            if index.profiles.iter().any(|record| {
                record
                    .verge_origin
                    .as_ref()
                    .is_some_and(|(path, id)| path == &source && id == uid)
            }) {
                report.existing += 1;
                continue;
            }
            let Ok(base) = read(&root, file) else {
                report.skipped += 1;
                continue;
            };
            if yaml(&base).is_err() {
                report.skipped += 1;
                continue;
            }
            let options = item.option.as_ref();
            let local_merge = profile_override(
                &root,
                &by_id,
                options.and_then(|o| o.merge.as_deref()),
                "Merge",
                "merge",
            )
            .and_then(|source| source.map(|source| yaml(&source)).transpose());
            let local_script = profile_override(
                &root,
                &by_id,
                options.and_then(|o| o.script.as_deref()),
                "Script",
                "script",
            );
            let (Ok(local_merge), Ok(local_script)) = (local_merge, local_script) else {
                report.skipped += 1;
                continue;
            };
            let overrides = match (&global_merge, local_merge) {
                (Some(global), Some(local)) => {
                    let mut merged = global.clone();
                    merge(&mut merged, local);
                    Some(merged)
                }
                (Some(global), None) => Some(global.clone()),
                (None, local) => local,
            }
            .map(|overlay| encode_yaml(&overlay))
            .transpose()?;
            let script = combine_scripts(global_script.clone(), local_script);
            if needs_list_review(&root, &by_id, options) {
                report.extra_overrides += 1;
            }
            let id = Uuid::new_v4().to_string();
            for (extension, content) in [
                ("yaml", Some(base)),
                ("merge.yaml", overrides),
                ("js", script),
            ] {
                if let Some(content) = content {
                    write_atomic(&self.profile_path(&id, extension)?, content.as_bytes())?;
                }
            }
            let url = item.url.as_deref().filter(|url| {
                reqwest::Url::parse(url).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url.username().is_empty()
                        && url.password().is_none()
                })
            });
            index.profiles.push(Record {
                id,
                name: name.into(),
                source: url.unwrap_or("verge").into(),
                subscription: item.extra.as_ref().map(|usage| SubscriptionUsage {
                    upload: usage.upload.unwrap_or_default(),
                    download: usage.download.unwrap_or_default(),
                    total: usage.total.filter(|&total| total > 0),
                    expires_at: usage.expire.filter(|&expire| expire > 0),
                }),
                verge_origin: Some((source.clone(), uid.into())),
            });
            report.imported += 1;
        }
        if report.imported != 0 {
            self.save(&index)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DIRECT_PROFILE, DownloadedProfile};

    #[test]
    fn migration_preserves_sources_and_active_profile_on_retry()
    -> Result<(), Box<dyn std::error::Error>> {
        let base = tempfile::tempdir()?;
        let verge = base.path().join("clash-verge-rev");
        let profiles = verge.join("profiles");
        fs::create_dir_all(&profiles)?;
        let index = r#"
current: R-test
items:
  - {uid: Merge, type: merge, file: global.yaml}
  - {uid: Script, type: script, file: global.js}
  - {uid: M-test, type: merge, file: local-merge.yaml}
  - {uid: S-test, type: script, file: local.js}
  - {uid: List, type: rules, file: rules.yaml}
  - uid: R-test
    type: remote
    name: Test Subscription
    file: cached.yaml
    url: https://example.test/sub?token=fixture
    extra: {download: 12, total: 20, expire: 2000000000}
    option: {merge: M-test, script: S-test, rules: List}
  - {uid: L-invalid, type: local, file: ../profiles.yaml}
"#;
        fs::write(verge.join("profiles.yaml"), index)?;
        fs::write(profiles.join("cached.yaml"), DIRECT_PROFILE)?;
        fs::write(profiles.join("global.yaml"), "dns: {enable: true}\n")?;
        fs::write(
            profiles.join("local-merge.yaml"),
            "dns: {respect-rules: true}\n",
        )?;
        fs::write(
            profiles.join("global.js"),
            "function main(c) { c.ipv6 = true; return c; }",
        )?;
        fs::write(
            profiles.join("local.js"),
            "function main(c) { if (c.ipv6) c['log-level'] = 'debug'; return c; }",
        )?;
        fs::write(
            profiles.join("rules.yaml"),
            "prepend: ['DOMAIN,example.test,DIRECT']\n",
        )?;
        let repo = ProfileRepository::open(base.path().join("gale"))?;
        let original = repo.import(
            "Direct".into(),
            "builtin".into(),
            DownloadedProfile {
                yaml: DIRECT_PROFILE.into(),
                subscription: None,
            },
        )?;
        repo.select(&original)?;
        let report = repo.import_verge(Some(verge.clone()))?;
        assert_eq!(report.imported, 1);
        assert_eq!(report.extra_overrides, 1);
        assert_eq!(report.skipped, 1);
        assert_eq!(
            report.previous_active_name.as_deref(),
            Some("Test Subscription")
        );
        let snapshot = repo.snapshot()?;
        assert_eq!(snapshot.selected.as_deref(), Some(original.as_str()));
        let profile = snapshot
            .profiles
            .iter()
            .find(|profile| profile.refreshable)
            .ok_or("missing migration")?;
        assert_eq!(profile.source, "example.test");
        assert_eq!(
            profile.subscription.as_ref().and_then(|usage| usage.total),
            Some(20)
        );
        let effective = yaml(&repo.effective(&profile.id, serde_json::json!({}))?)?;
        assert_eq!(effective["log-level"], "debug");
        assert_eq!(effective["dns"]["enable"], true);
        assert_eq!(effective["dns"]["respect-rules"], true);
        let retry = repo.import_verge(Some(verge.clone()))?;
        assert_eq!((retry.imported, retry.existing), (0, 1));
        assert_eq!(fs::read_to_string(verge.join("profiles.yaml"))?, index);
        assert_eq!(
            fs::read_to_string(profiles.join("cached.yaml"))?,
            DIRECT_PROFILE
        );
        assert_eq!(repo.snapshot()?, snapshot);
        Ok(())
    }
}
