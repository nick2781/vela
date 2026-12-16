use crate::matcher::{CompiledMatcher, MatchTarget};
use crate::traits::{
    DecodeConfidence, MockResponse, PayloadMeta, ProtocolDecoderPlugin, RequestContext,
    ResponseContext, TrafficPipelineHook, resolve_relative_path,
};
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;
use vela_domain::{
    CaptureHeader, PLUGIN_YAML_RULES, RequestMutation, ResponseMutation, RuleHitRecord,
    RuleHitStage, RulePack, RulePackSource, RulePackSummary, RuleTestInput, RuleTestResult,
    TrafficRule, VelaError,
};

struct CompiledRule {
    rule: TrafficRule,
    matcher: CompiledMatcher,
    req_url_re: Option<Regex>,
    req_body_re: Option<Regex>,
    res_body_re: Option<Regex>,
}

struct LoadedRulePack {
    pack: RulePack,
    compiled: Vec<CompiledRule>,
    source: RulePackSource,
    file_path: Option<PathBuf>,
    expires_at_ms: Option<i64>,
    raw_yaml: String,
    hit_count: AtomicU64,
}

/// Built-in Layer 2 declarative YAML Rule Pack engine (`~/.vela/rules.d/*.yaml` + ephemeral Agent TTL packs).
pub struct YamlRulePackEngine {
    rules_dir: PathBuf,
    packs: RwLock<Vec<LoadedRulePack>>,
}

impl YamlRulePackEngine {
    pub fn new(rules_dir: PathBuf) -> Self {
        Self {
            rules_dir,
            packs: RwLock::new(Vec::new()),
        }
    }

    pub fn rules_dir(&self) -> &Path {
        &self.rules_dir
    }

    pub fn reload_from_disk(&self) -> Result<usize, VelaError> {
        if !self.rules_dir.exists() {
            let _ = std::fs::create_dir_all(&self.rules_dir);
        }
        let mut disk_packs = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&self.rules_dir) {
            let mut paths: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("yaml" | "yml")))
                .collect();
            paths.sort();

            for path in paths {
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    continue;
                };
                match compile_pack_from_yaml(&raw, RulePackSource::File, Some(path.clone()), None) {
                    Ok(loaded) => disk_packs.push(loaded),
                    Err(err) => {
                        tracing::warn!(
                            "Skipping invalid YAML rule pack {}: {}",
                            path.display(),
                            err
                        );
                    }
                }
            }
        }

        let now = now_ms();
        if let Ok(mut guard) = self.packs.write() {
            // Preserve live non-expired ephemeral Agent packs across disk reloads.
            let mut preserved: Vec<LoadedRulePack> = guard
                .drain(..)
                .filter(|p| {
                    p.source == RulePackSource::AgentEphemeral
                        && p.expires_at_ms.is_none_or(|exp| exp > now)
                })
                .collect();
            preserved.extend(disk_packs);
            sort_packs(&mut preserved);
            *guard = preserved;
            return Ok(guard.len());
        }
        Ok(0)
    }

    pub fn validate_yaml(raw: &str) -> Result<RulePack, VelaError> {
        let loaded = compile_pack_from_yaml(raw, RulePackSource::File, None, None)?;
        Ok(loaded.pack)
    }

    pub fn test_yaml(
        raw: &str,
        input: &RuleTestInput,
        decoders: &[&dyn ProtocolDecoderPlugin],
    ) -> RuleTestResult {
        let loaded = match compile_pack_from_yaml(raw, RulePackSource::File, None, None) {
            Ok(p) => p,
            Err(err) => {
                return RuleTestResult {
                    valid: false,
                    final_method: input.method.clone(),
                    final_url: input.url.clone(),
                    errors: vec![err.to_string()],
                    ..RuleTestResult::default()
                };
            }
        };

        let (host, path) = split_url_host_path(&input.url);
        let headers: Vec<CaptureHeader> = input
            .headers
            .iter()
            .map(|(name, value)| CaptureHeader {
                name: name.clone(),
                value: value.clone(),
            })
            .collect();

        let mut req = RequestContext {
            method: if input.method.trim().is_empty() {
                "GET".into()
            } else {
                input.method.to_ascii_uppercase()
            },
            url: input.url.clone(),
            original_url: None,
            host,
            path,
            client_ip: input
                .client_ip
                .clone()
                .unwrap_or_else(|| "127.0.0.1".into()),
            client_process: input.process.clone(),
            headers,
            body: input.request_body.as_bytes().to_vec(),
            hits: Vec::new(),
            mutated: false,
        };

        let mut errors = Vec::new();
        if let Err(err) = apply_pack_request(&loaded, &mut req, decoders) {
            errors.push(err.to_string());
        }

        let mut mocked = false;
        let mut mock_status = None;
        let mut final_status = input.status;
        let mut res = ResponseContext {
            status: input.status.unwrap_or(200),
            delay_ms: 0,
            headers: req.headers.clone(),
            body: input.response_body.as_bytes().to_vec(),
            hits: Vec::new(),
            mutated: false,
        };

        match check_pack_mock(&loaded, &req) {
            Ok(Some(mock)) => {
                mocked = true;
                mock_status = Some(mock.status);
                final_status = Some(mock.status);
                res.status = mock.status;
                res.headers = mock.headers;
                res.body = mock.body;
                res.hits.push(mock.hit);
            }
            Ok(None) => {
                if let Err(err) = apply_pack_response(&loaded, &req, &mut res, decoders) {
                    errors.push(err.to_string());
                }
                final_status = Some(res.status);
            }
            Err(err) => errors.push(err.to_string()),
        }

        let mut matched_hits = req.hits.clone();
        matched_hits.extend(res.hits.clone());

        let mut final_headers = BTreeMap::new();
        for h in &res.headers {
            final_headers.insert(h.name.clone(), h.value.clone());
        }

        RuleTestResult {
            valid: errors.is_empty(),
            matched_hits,
            final_method: req.method,
            final_url: req.url,
            mocked,
            mock_status,
            final_status,
            final_request_body: String::from_utf8_lossy(&req.body).into_owned(),
            final_response_body: String::from_utf8_lossy(&res.body).into_owned(),
            final_headers,
            errors,
        }
    }

    pub fn apply_yaml(
        &self,
        raw: &str,
        ephemeral: bool,
        ttl_secs: Option<u64>,
    ) -> Result<RulePackSummary, VelaError> {
        let source = if ephemeral {
            RulePackSource::AgentEphemeral
        } else {
            RulePackSource::File
        };
        let expires_at_ms = if ephemeral {
            let secs = ttl_secs.unwrap_or(900); // default 15m TTL for ephemeral agent packs
            Some(now_ms().saturating_add(i64::try_from(secs).unwrap_or(900) * 1_000))
        } else {
            None
        };

        let mut loaded = compile_pack_from_yaml(raw, source, None, expires_at_ms)?;
        if !ephemeral {
            if !self.rules_dir.exists() {
                std::fs::create_dir_all(&self.rules_dir)
                    .map_err(|e| VelaError::Io(e.to_string()))?;
            }
            let file_name = format!("{}.yaml", sanitize_filename(&loaded.pack.name));
            let path = self.rules_dir.join(file_name);
            std::fs::write(&path, raw).map_err(|e| VelaError::Io(e.to_string()))?;
            loaded.file_path = Some(path);
        }

        let summary = summarize_pack(&loaded);
        if let Ok(mut guard) = self.packs.write() {
            guard.retain(|p| p.pack.name != loaded.pack.name);
            guard.push(loaded);
            sort_packs(&mut guard);
        }
        Ok(summary)
    }

    pub fn set_pack_enabled(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<RulePackSummary, VelaError> {
        let mut guard = self
            .packs
            .write()
            .map_err(|_| VelaError::Unavailable("Rule pack lock poisoned".into()))?;
        let pack = guard
            .iter_mut()
            .find(|p| p.pack.name == name)
            .ok_or_else(|| VelaError::Configuration(format!("Rule pack `{name}` not found")))?;
        pack.pack.enabled = enabled;
        if let Ok(serialized) = serde_saphyr::to_string(&pack.pack) {
            pack.raw_yaml = serialized.clone();
            if let Some(path) = &pack.file_path {
                let _ = std::fs::write(path, serialized);
            }
        }
        Ok(summarize_pack(pack))
    }

    pub fn remove_pack(&self, name: &str) -> Result<bool, VelaError> {
        let mut guard = self
            .packs
            .write()
            .map_err(|_| VelaError::Unavailable("Rule pack lock poisoned".into()))?;
        let mut removed_path = None;
        let before = guard.len();
        guard.retain(|p| {
            if p.pack.name == name {
                removed_path = p.file_path.clone();
                false
            } else {
                true
            }
        });
        if let Some(path) = removed_path {
            let _ = std::fs::remove_file(path);
        }
        Ok(guard.len() != before)
    }

    pub fn clear_ephemeral(&self) -> usize {
        let Ok(mut guard) = self.packs.write() else {
            return 0;
        };
        let before = guard.len();
        guard.retain(|p| p.source != RulePackSource::AgentEphemeral);
        before.saturating_sub(guard.len())
    }

    pub fn prune_expired(&self) {
        let now = now_ms();
        if let Ok(mut guard) = self.packs.write() {
            guard.retain(|p| p.expires_at_ms.is_none_or(|exp| exp > now));
        }
    }

    pub fn summaries(&self) -> Vec<RulePackSummary> {
        self.prune_expired();
        let Ok(guard) = self.packs.read() else {
            return Vec::new();
        };
        guard.iter().map(summarize_pack).collect()
    }
}

impl TrafficPipelineHook for YamlRulePackEngine {
    fn id(&self) -> &str {
        PLUGIN_YAML_RULES
    }

    fn priority(&self) -> i32 {
        50
    }

    fn on_request(
        &self,
        req: &mut RequestContext,
        decoders: &[&dyn ProtocolDecoderPlugin],
    ) -> Result<(), VelaError> {
        self.prune_expired();
        let Ok(guard) = self.packs.read() else {
            return Ok(());
        };
        for pack in guard.iter() {
            if !pack.pack.enabled {
                continue;
            }
            apply_pack_request(pack, req, decoders)?;
        }
        Ok(())
    }

    fn on_mock(&self, req: &RequestContext) -> Result<Option<MockResponse>, VelaError> {
        self.prune_expired();
        let Ok(guard) = self.packs.read() else {
            return Ok(None);
        };
        for pack in guard.iter() {
            if !pack.pack.enabled {
                continue;
            }
            if let Some(mock) = check_pack_mock(pack, req)? {
                return Ok(Some(mock));
            }
        }
        Ok(None)
    }

    fn on_response(
        &self,
        req: &RequestContext,
        res: &mut ResponseContext,
        decoders: &[&dyn ProtocolDecoderPlugin],
    ) -> Result<(), VelaError> {
        self.prune_expired();
        let Ok(guard) = self.packs.read() else {
            return Ok(());
        };
        for pack in guard.iter() {
            if !pack.pack.enabled {
                continue;
            }
            apply_pack_response(pack, req, res, decoders)?;
        }
        Ok(())
    }
}

fn compile_pack_from_yaml(
    raw: &str,
    source: RulePackSource,
    file_path: Option<PathBuf>,
    expires_at_ms: Option<i64>,
) -> Result<LoadedRulePack, VelaError> {
    let mut pack: RulePack = serde_saphyr::from_str(raw)
        .map_err(|e| VelaError::Configuration(format!("Invalid YAML rule pack: {e}")))?;
    if pack.name.trim().is_empty() {
        let fallback = file_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("unnamed-pack")
            .to_owned();
        pack.name = fallback;
    }

    let mut compiled = Vec::with_capacity(pack.rules.len());
    for (idx, mut rule) in pack.rules.clone().into_iter().enumerate() {
        if rule.id.trim().is_empty() {
            rule.id = format!("rule-{}", idx + 1);
        }
        if let Some(map_local) = rule.map_local.as_ref()
            && map_local.path.trim().is_empty()
        {
            return Err(VelaError::Configuration(format!(
                "map_local.path cannot be empty in rule `{}`",
                rule.id
            )));
        }
        if let Some(mock) = rule.mock.as_ref()
            && let Some(file_ref) = mock.body_file.as_deref()
            && file_ref.trim().is_empty()
        {
            return Err(VelaError::Configuration(format!(
                "mock.file / mock.body_file cannot be empty in rule `{}`",
                rule.id
            )));
        }
        let matcher = CompiledMatcher::compile(&rule.matcher)?;
        let req_url_re = rule
            .request
            .as_ref()
            .and_then(|r| r.url_rewrite.as_ref())
            .map(|act| {
                Regex::new(&act.regex).map_err(|e| {
                    VelaError::Configuration(format!(
                        "Invalid url_rewrite regex in rule `{}`: {e}",
                        rule.id
                    ))
                })
            })
            .transpose()?;
        let req_body_re = rule
            .request
            .as_ref()
            .and_then(|r| r.body_replace.as_ref())
            .map(|act| {
                Regex::new(&act.regex).map_err(|e| {
                    VelaError::Configuration(format!(
                        "Invalid request body_replace regex in rule `{}`: {e}",
                        rule.id
                    ))
                })
            })
            .transpose()?;
        let res_body_re = rule
            .response
            .as_ref()
            .and_then(|r| r.body_replace.as_ref())
            .map(|act| {
                Regex::new(&act.regex).map_err(|e| {
                    VelaError::Configuration(format!(
                        "Invalid response body_replace regex in rule `{}`: {e}",
                        rule.id
                    ))
                })
            })
            .transpose()?;
        compiled.push(CompiledRule {
            rule,
            matcher,
            req_url_re,
            req_body_re,
            res_body_re,
        });
    }

    Ok(LoadedRulePack {
        pack,
        compiled,
        source,
        file_path,
        expires_at_ms,
        raw_yaml: raw.to_owned(),
        hit_count: AtomicU64::new(0),
    })
}

fn apply_pack_request(
    pack: &LoadedRulePack,
    req: &mut RequestContext,
    decoders: &[&dyn ProtocolDecoderPlugin],
) -> Result<(), VelaError> {
    for cr in &pack.compiled {
        if !cr.rule.enabled {
            continue;
        }
        let Some(mutation) = cr.rule.request.as_ref() else {
            continue;
        };
        if mutation.is_empty() {
            continue;
        }
        let body_text = req.body_text();
        let target = MatchTarget {
            method: &req.method,
            url: &req.url,
            host: &req.host,
            path: &req.path,
            status: None,
            process: req.client_process.as_deref(),
            client_ip: &req.client_ip,
            headers: &req.headers,
            body: &body_text,
        };
        let matched = cr.matcher.matches(&target)
            || req.original_url.as_deref().is_some_and(|orig_url| {
                let (orig_host, orig_path) = split_url_host_path(orig_url);
                let orig_target = MatchTarget {
                    url: orig_url,
                    host: &orig_host,
                    path: &orig_path,
                    ..target
                };
                cr.matcher.matches(&orig_target)
            });
        if !matched {
            continue;
        }

        let summary = apply_request_mutation(
            req,
            mutation,
            cr.req_url_re.as_ref(),
            cr.req_body_re.as_ref(),
            decoders,
        )?;
        pack.hit_count.fetch_add(1, Ordering::Relaxed);
        req.mutated = true;
        req.hits.push(RuleHitRecord {
            pack: pack.pack.name.clone(),
            rule_id: cr.rule.id.clone(),
            stage: RuleHitStage::Request,
            summary,
        });
    }
    Ok(())
}

fn check_pack_mock(
    pack: &LoadedRulePack,
    req: &RequestContext,
) -> Result<Option<MockResponse>, VelaError> {
    for cr in &pack.compiled {
        if !cr.rule.enabled {
            continue;
        }
        if cr.rule.map_local.is_none() && cr.rule.mock.is_none() {
            continue;
        }
        let body_text = req.body_text();
        let target = MatchTarget {
            method: &req.method,
            url: &req.url,
            host: &req.host,
            path: &req.path,
            status: None,
            process: req.client_process.as_deref(),
            client_ip: &req.client_ip,
            headers: &req.headers,
            body: &body_text,
        };
        let matched = cr.matcher.matches(&target)
            || req.original_url.as_deref().is_some_and(|orig_url| {
                let (orig_host, orig_path) = split_url_host_path(orig_url);
                let orig_target = MatchTarget {
                    url: orig_url,
                    host: &orig_host,
                    path: &orig_path,
                    ..target
                };
                cr.matcher.matches(&orig_target)
            });
        if !matched {
            continue;
        }

        let base_dir = pack.file_path.as_deref().and_then(Path::parent);

        if let Some(map_local) = cr.rule.map_local.as_ref() {
            let resolved = resolve_relative_path(base_dir, &map_local.path);
            let body = read_local_response_file(&resolved)?;
            let mut headers = Vec::new();
            let mut has_ct = false;
            for (k, v) in &map_local.headers {
                if k.eq_ignore_ascii_case("content-type") {
                    has_ct = true;
                }
                headers.push(CaptureHeader {
                    name: k.clone(),
                    value: v.clone(),
                });
            }
            if !has_ct {
                let ct = map_local
                    .content_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| detect_mime_type(&resolved).to_owned());
                headers.push(CaptureHeader {
                    name: "Content-Type".into(),
                    value: ct,
                });
            }
            let file_label = resolved
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&map_local.path);
            pack.hit_count.fetch_add(1, Ordering::Relaxed);
            return Ok(Some(MockResponse {
                status: map_local.status,
                delay_ms: map_local.delay_ms,
                headers,
                body,
                hit: RuleHitRecord {
                    pack: pack.pack.name.clone(),
                    rule_id: cr.rule.id.clone(),
                    stage: RuleHitStage::Mock,
                    summary: format!(
                        "Map Local HTTP {} ({}){}",
                        map_local.status,
                        file_label,
                        if map_local.delay_ms > 0 {
                            format!(" (+{}ms)", map_local.delay_ms)
                        } else {
                            String::new()
                        }
                    ),
                },
            }));
        }

        if let Some(mock) = cr.rule.mock.as_ref() {
            let (body, detected_mime) = if let Some(file_ref) = mock.body_file.as_deref() {
                let resolved = resolve_relative_path(base_dir, file_ref);
                let data = read_local_response_file(&resolved)?;
                (data, Some(detect_mime_type(&resolved)))
            } else {
                (mock.body.as_deref().unwrap_or("").as_bytes().to_vec(), None)
            };

            let mut headers = Vec::new();
            let mut has_ct = false;
            for (k, v) in &mock.headers {
                if k.eq_ignore_ascii_case("content-type") {
                    has_ct = true;
                }
                headers.push(CaptureHeader {
                    name: k.clone(),
                    value: v.clone(),
                });
            }
            if !has_ct {
                let ct = mock
                    .content_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| detected_mime.unwrap_or("application/json").to_owned());
                headers.push(CaptureHeader {
                    name: "Content-Type".into(),
                    value: ct,
                });
            }

            pack.hit_count.fetch_add(1, Ordering::Relaxed);
            return Ok(Some(MockResponse {
                status: mock.status,
                delay_ms: mock.delay_ms,
                headers,
                body,
                hit: RuleHitRecord {
                    pack: pack.pack.name.clone(),
                    rule_id: cr.rule.id.clone(),
                    stage: RuleHitStage::Mock,
                    summary: format!(
                        "Mock HTTP {}{}",
                        mock.status,
                        if mock.delay_ms > 0 {
                            format!(" (+{}ms)", mock.delay_ms)
                        } else {
                            String::new()
                        }
                    ),
                },
            }));
        }
    }
    Ok(None)
}

const MAX_LOCAL_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

fn read_local_response_file(path: &Path) -> Result<Vec<u8>, VelaError> {
    let meta = std::fs::metadata(path).map_err(|e| {
        VelaError::Io(format!(
            "Failed to access local response file `{}`: {e}",
            path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(VelaError::Configuration(format!(
            "Local response path `{}` is not a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_LOCAL_RESPONSE_BYTES {
        return Err(VelaError::Configuration(format!(
            "Local response file `{}` exceeds {} byte limit",
            path.display(),
            MAX_LOCAL_RESPONSE_BYTES
        )));
    }
    std::fs::read(path).map_err(|e| {
        VelaError::Io(format!(
            "Failed to read local response file `{}`: {e}",
            path.display()
        ))
    })
}

pub fn detect_mime_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("json") => "application/json; charset=utf-8",
        Some("js" | "mjs" | "cjs") => "application/javascript; charset=utf-8",
        Some("ts") => "text/typescript; charset=utf-8",
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("txt" | "log") => "text/plain; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("yaml" | "yml") => "application/yaml; charset=utf-8",
        Some("toml") => "application/toml; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("pdf") => "application/pdf",
        Some("wasm") => "application/wasm",
        Some("pb" | "binpb") => "application/x-protobuf",
        _ => "application/octet-stream",
    }
}

fn apply_pack_response(
    pack: &LoadedRulePack,
    req: &RequestContext,
    res: &mut ResponseContext,
    decoders: &[&dyn ProtocolDecoderPlugin],
) -> Result<(), VelaError> {
    for cr in &pack.compiled {
        if !cr.rule.enabled {
            continue;
        }
        let Some(mutation) = cr.rule.response.as_ref() else {
            continue;
        };
        if mutation.is_empty() {
            continue;
        }
        let mut combined_headers = req.headers.clone();
        combined_headers.extend_from_slice(&res.headers);
        let body_text = res.body_text();
        let target = MatchTarget {
            method: &req.method,
            url: &req.url,
            host: &req.host,
            path: &req.path,
            status: Some(res.status),
            process: req.client_process.as_deref(),
            client_ip: &req.client_ip,
            headers: &combined_headers,
            body: &body_text,
        };
        let matched = cr.matcher.matches(&target)
            || req.original_url.as_deref().is_some_and(|orig_url| {
                let (orig_host, orig_path) = split_url_host_path(orig_url);
                let orig_target = MatchTarget {
                    url: orig_url,
                    host: &orig_host,
                    path: &orig_path,
                    ..target
                };
                cr.matcher.matches(&orig_target)
            });
        if !matched {
            continue;
        }

        let summary =
            apply_response_mutation(req, res, mutation, cr.res_body_re.as_ref(), decoders)?;
        pack.hit_count.fetch_add(1, Ordering::Relaxed);
        res.mutated = true;
        res.hits.push(RuleHitRecord {
            pack: pack.pack.name.clone(),
            rule_id: cr.rule.id.clone(),
            stage: RuleHitStage::Response,
            summary,
        });
    }
    Ok(())
}

fn apply_request_mutation(
    req: &mut RequestContext,
    mutation: &RequestMutation,
    url_re: Option<&Regex>,
    body_re: Option<&Regex>,
    decoders: &[&dyn ProtocolDecoderPlugin],
) -> Result<String, VelaError> {
    let mut actions = Vec::new();
    if let Some(m) = mutation.method.as_deref()
        && !m.trim().is_empty()
    {
        req.method = m.trim().to_ascii_uppercase();
        actions.push(format!("method→{}", req.method));
    }
    if let (Some(re), Some(act)) = (url_re, mutation.url_rewrite.as_ref()) {
        let updated = re.replace_all(&req.url, act.replace.as_str()).into_owned();
        if updated != req.url {
            if req.original_url.is_none() {
                req.original_url = Some(req.url.clone());
            }
            req.url = updated;
            let (host, path) = split_url_host_path(&req.url);
            req.host = host;
            req.path = path;
            actions.push("url_rewrite".into());
        }
    }
    if (!mutation.set_query.is_empty() || !mutation.del_query.is_empty())
        && let Ok(mut parsed) = Url::parse(&req.url)
    {
        let mut pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .filter(|(k, _)| !mutation.del_query.iter().any(|d| d == k))
            .collect();
        for (k, v) in &mutation.set_query {
            if let Some(existing) = pairs.iter_mut().find(|(ek, _)| ek == k) {
                existing.1 = v.clone();
            } else {
                pairs.push((k.clone(), v.clone()));
            }
        }
        {
            let mut qp = parsed.query_pairs_mut();
            qp.clear();
            for (k, v) in pairs {
                qp.append_pair(&k, &v);
            }
        }
        req.url = parsed.to_string();
        let (host, path) = split_url_host_path(&req.url);
        req.host = host;
        req.path = path;
        actions.push("query".into());
    }
    for del in &mutation.del_headers {
        if req.remove_header(del) {
            actions.push(format!("-header:{del}"));
        }
    }
    for (k, v) in &mutation.set_headers {
        req.set_header(k, v);
        actions.push(format!("+header:{k}"));
    }
    if let Some(new_body) = mutation.set_body.as_deref() {
        req.body = new_body.as_bytes().to_vec();
        actions.push("set_body".into());
    }
    if let (Some(re), Some(act)) = (body_re, mutation.body_replace.as_ref()) {
        let text = req.body_text();
        let replaced = re.replace_all(&text, act.replace.as_str()).into_owned();
        req.body = replaced.into_bytes();
        actions.push("body_replace".into());
    }
    if let Some(patch) = mutation.json_patch.as_ref() {
        let meta =
            PayloadMeta::from_request(&req.method, &req.url, &req.host, &req.path, &req.headers);
        if apply_json_or_protocol_patch(&meta, &mut req.body, patch, decoders)? {
            actions.push("json_patch".into());
        }
    }
    if actions.is_empty() {
        actions.push("matched".into());
    }
    Ok(actions.join(", "))
}

fn apply_response_mutation(
    req: &RequestContext,
    res: &mut ResponseContext,
    mutation: &ResponseMutation,
    body_re: Option<&Regex>,
    decoders: &[&dyn ProtocolDecoderPlugin],
) -> Result<String, VelaError> {
    let mut actions = Vec::new();
    if let Some(code) = mutation.set_status {
        res.status = code;
        actions.push(format!("status→{code}"));
    }
    if mutation.delay_ms > 0 {
        res.delay_ms = res.delay_ms.saturating_add(mutation.delay_ms);
        actions.push(format!("delay+{}ms", mutation.delay_ms));
    }
    for del in &mutation.del_headers {
        if res.remove_header(del) {
            actions.push(format!("-header:{del}"));
        }
    }
    for (k, v) in &mutation.set_headers {
        res.set_header(k, v);
        actions.push(format!("+header:{k}"));
    }
    if let Some(new_body) = mutation.set_body.as_deref() {
        res.body = new_body.as_bytes().to_vec();
        actions.push("set_body".into());
    }
    if let (Some(re), Some(act)) = (body_re, mutation.body_replace.as_ref()) {
        let text = res.body_text();
        let replaced = re.replace_all(&text, act.replace.as_str()).into_owned();
        res.body = replaced.into_bytes();
        actions.push("body_replace".into());
    }
    if let Some(patch) = mutation.json_patch.as_ref() {
        let meta =
            PayloadMeta::from_response(&req.method, &req.url, &req.host, &req.path, &res.headers);
        if apply_json_or_protocol_patch(&meta, &mut res.body, patch, decoders)? {
            actions.push("json_patch".into());
        }
    }
    if actions.is_empty() {
        actions.push("matched".into());
    }
    Ok(actions.join(", "))
}

/// Applies RFC 7396 JSON Merge Patch directly to JSON bodies, OR decodes Protobuf/RPC via
/// `ProtocolDecoderPlugin`, patches the decoded JSON, and re-encodes back to binary!
fn apply_json_or_protocol_patch(
    meta: &PayloadMeta,
    body: &mut Vec<u8>,
    patch: &Value,
    decoders: &[&dyn ProtocolDecoderPlugin],
) -> Result<bool, VelaError> {
    if let Ok(text) = std::str::from_utf8(body) {
        let trimmed = text.trim();
        if (trimmed.starts_with('{') || trimmed.starts_with('['))
            && let Ok(mut doc) = serde_json::from_str::<Value>(trimmed)
        {
            merge_json_patch(&mut doc, patch);
            *body = serde_json::to_vec(&doc).unwrap_or_else(|_| body.clone());
            return Ok(true);
        }
    }

    // Try registered protocol decoders (e.g., Protobuf / gRPC) for binary decode -> patch -> encode!
    let best = decoders
        .iter()
        .filter_map(|d| {
            let conf = d.detect(meta, body);
            (conf > DecodeConfidence::None).then_some((conf, *d))
        })
        .max_by_key(|(conf, _)| *conf);

    if let Some((_, decoder)) = best {
        let mut decoded = decoder.decode(meta, body)?;
        if decoded.schema_resolved {
            merge_json_patch(&mut decoded.json, patch);
            let reencoded = decoder.encode(meta, &decoded)?;
            *body = reencoded;
            return Ok(true);
        }
    }
    Ok(false)
}

/// RFC 7396 JSON Merge Patch.
pub fn merge_json_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_map) = patch {
        if !target.is_object() {
            *target = Value::Object(serde_json::Map::new());
        }
        if let Value::Object(target_map) = target {
            for (k, v) in patch_map {
                if v.is_null() {
                    target_map.remove(k);
                } else if let Some(existing) = target_map.get_mut(k) {
                    merge_json_patch(existing, v);
                } else {
                    target_map.insert(k.clone(), v.clone());
                }
            }
        }
    } else {
        *target = patch.clone();
    }
}

fn summarize_pack(loaded: &LoadedRulePack) -> RulePackSummary {
    RulePackSummary {
        name: loaded.pack.name.clone(),
        description: loaded.pack.description.clone(),
        enabled: loaded.pack.enabled,
        priority: loaded.pack.priority,
        source: loaded.source,
        file_path: loaded
            .file_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        expires_at_ms: loaded.expires_at_ms,
        rule_count: loaded.pack.rules.len(),
        hit_count: loaded.hit_count.load(Ordering::Relaxed),
        raw_yaml: loaded.raw_yaml.clone(),
        rules: loaded.pack.rules.clone(),
    }
}

fn sort_packs(packs: &mut [LoadedRulePack]) {
    packs.sort_by(|a, b| {
        a.pack
            .priority
            .cmp(&b.pack.priority)
            .then_with(|| a.pack.name.cmp(&b.pack.name))
    });
}

fn sanitize_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('-');
    if trimmed.is_empty() {
        "rule-pack".into()
    } else {
        trimmed.to_owned()
    }
}

fn split_url_host_path(raw: &str) -> (String, String) {
    if let Ok(parsed) = Url::parse(raw) {
        let host = parsed.host_str().unwrap_or("").to_owned();
        let mut path = parsed.path().to_owned();
        if let Some(q) = parsed.query() {
            path.push('?');
            path.push_str(q);
        }
        (host, path)
    } else {
        (String::new(), raw.to_owned())
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protobuf::ProtobufDecoderPlugin;
    use crate::traits::DecodedPayload;
    use vela_domain::{ProtobufConfig, ProtobufEndpointMapping, TrafficMatcher};

    #[test]
    fn yaml_rule_pack_rewrites_json_and_mocks() -> Result<(), Box<dyn std::error::Error>> {
        let yaml = r#"
version: 1
name: checkout-pack
enabled: true
priority: 10
rules:
  - id: rewrite-host-and-body
    match:
      method: POST
      url: "/^https://api\\.example\\.com/v2/orders/"
    request:
      url_rewrite:
        regex: "^https://api\\."
        replace: "https://staging-api."
      set_headers:
        X-Canary: "true"
      json_patch:
        debug: true
    response:
      set_status: 201
      json_patch:
        data:
          is_vip: true
"#;
        let input = RuleTestInput {
            method: "POST".into(),
            url: "https://api.example.com/v2/orders/create".into(),
            status: Some(200),
            request_body: r#"{"item":"pro"}"#.into(),
            response_body: r#"{"data":{"is_vip":false,"plan":"free"}}"#.into(),
            ..RuleTestInput::default()
        };
        let res = YamlRulePackEngine::test_yaml(yaml, &input, &[]);
        assert!(res.valid, "errors: {:?}", res.errors);
        assert_eq!(
            res.final_url,
            "https://staging-api.example.com/v2/orders/create"
        );
        assert_eq!(res.final_status, Some(201));
        assert!(res.final_request_body.contains("\"debug\":true"));
        assert!(res.final_response_body.contains("\"is_vip\":true"));
        assert!(res.final_response_body.contains("\"plan\":\"free\""));
        assert_eq!(res.matched_hits.len(), 2);
        Ok(())
    }

    #[test]
    fn yaml_json_patch_rewrites_live_protobuf_binary() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("user.proto"),
            r#"
syntax = "proto3";
package user.v1;
message Profile {
  string name = 1;
  bool is_vip = 2;
  int32 quota = 3;
}
"#,
        )?;
        let pb = ProtobufDecoderPlugin::new();
        pb.load_config(
            ProtobufConfig {
                include_dirs: vec![dir.path().to_string_lossy().into_owned()],
                files: Vec::new(),
                mappings: vec![ProtobufEndpointMapping {
                    id: "profile".into(),
                    matcher: TrafficMatcher {
                        url: Some("*/api/profile".into()),
                        ..TrafficMatcher::default()
                    },
                    request_type: None,
                    response_type: Some("user.v1.Profile".into()),
                }],
            },
            None,
        )?;

        let meta = PayloadMeta::from_response(
            "GET",
            "https://api.example.com/api/profile",
            "api.example.com",
            "/api/profile",
            &[CaptureHeader {
                name: "Content-Type".into(),
                value: "application/x-protobuf".into(),
            }],
        );
        let orig_bytes = pb.encode(
            &meta,
            &DecodedPayload {
                protocol: "Protobuf".into(),
                message_type: Some("user.v1.Profile".into()),
                grpc_framed: false,
                grpc_compressed: false,
                json: serde_json::json!({"name": "Bob", "isVip": false, "quota": 5}),
                pretty_text: String::new(),
                schema_resolved: true,
                ..DecodedPayload::default()
            },
        )?;

        let engine = YamlRulePackEngine::new(dir.path().join("rules.d"));
        engine.apply_yaml(
            r#"
version: 1
name: pb-vip
rules:
  - id: force-vip
    match:
      url: "*/api/profile"
    response:
      json_patch:
        isVip: true
        quota: 999
"#,
            true,
            Some(60),
        )?;

        let req = RequestContext {
            method: "GET".into(),
            url: "https://api.example.com/api/profile".into(),
            host: "api.example.com".into(),
            path: "/api/profile".into(),
            ..RequestContext::default()
        };
        let mut res = ResponseContext {
            status: 200,
            headers: vec![CaptureHeader {
                name: "Content-Type".into(),
                value: "application/x-protobuf".into(),
            }],
            body: orig_bytes,
            ..ResponseContext::default()
        };
        let decoders: [&dyn ProtocolDecoderPlugin; 1] = [&pb];
        engine.on_response(&req, &mut res, &decoders)?;

        let decoded_after = pb.decode(&meta, &res.body)?;
        assert_eq!(decoded_after.json["name"], "Bob");
        assert_eq!(decoded_after.json["isVip"], true);
        assert_eq!(decoded_after.json["quota"], 999);
        Ok(())
    }

    #[test]
    fn yaml_map_local_mock_file_and_response_delay() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let html_file = dir.path().join("landing.html");
        std::fs::write(&html_file, "<h1>Vela Map Local</h1>")?;
        let svg_file = dir.path().join("badge.svg");
        std::fs::write(&svg_file, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")?;

        let yaml = format!(
            r#"
version: 1
name: local-fixtures
rules:
  - id: map-html
    match:
      path: "/landing"
    map_local:
      path: "{}"
      status: 201
      delay_ms: 45
  - id: mock-svg-file
    match:
      path: "/badge.svg"
    mock:
      file: "{}"
      delay_ms: 30
  - id: slow-api
    match:
      path: "/slow"
    response:
      delay_ms: 120
      set_headers:
        X-Delayed: "yes"
"#,
            html_file.display(),
            svg_file.display()
        );

        let engine = YamlRulePackEngine::new(dir.path().join("rules.d"));
        engine.apply_yaml(&yaml, true, Some(60))?;

        // 1. map_local with MIME auto-detection + custom status + delay_ms
        let req_html = RequestContext {
            method: "GET".into(),
            url: "https://example.test/landing".into(),
            host: "example.test".into(),
            path: "/landing".into(),
            ..RequestContext::default()
        };
        let mock_html = engine.on_mock(&req_html)?.ok_or("expected map_local hit")?;
        assert_eq!(mock_html.status, 201);
        assert_eq!(mock_html.delay_ms, 45);
        assert_eq!(mock_html.body, b"<h1>Vela Map Local</h1>");
        assert!(mock_html.headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("content-type") && h.value == "text/html; charset=utf-8"
        }));

        // 2. mock.file alias with safe SVG MIME detection
        let req_svg = RequestContext {
            method: "GET".into(),
            url: "https://example.test/badge.svg".into(),
            host: "example.test".into(),
            path: "/badge.svg".into(),
            ..RequestContext::default()
        };
        let mock_svg = engine.on_mock(&req_svg)?.ok_or("expected mock.file hit")?;
        assert_eq!(mock_svg.status, 200);
        assert_eq!(mock_svg.delay_ms, 30);
        assert!(mock_svg.headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("content-type") && h.value == "image/svg+xml"
        }));

        // 3. response.delay_ms
        let req_slow = RequestContext {
            method: "GET".into(),
            url: "https://example.test/slow".into(),
            host: "example.test".into(),
            path: "/slow".into(),
            ..RequestContext::default()
        };
        let mut res_slow = ResponseContext {
            status: 200,
            ..ResponseContext::default()
        };
        engine.on_response(&req_slow, &mut res_slow, &[])?;
        assert!(res_slow.mutated);
        assert_eq!(res_slow.delay_ms, 120);
        assert!(res_slow.hits[0].summary.contains("delay+120ms"));

        // 4. Reject empty map_local path & unknown MIME falls back safely to octet-stream
        assert!(
            YamlRulePackEngine::validate_yaml(
                "version: 1\nname: bad\nrules:\n  - id: r1\n    match:\n      path: \"/x\"\n    map_local:\n      path: \"\"\n"
            )
            .is_err()
        );
        assert_eq!(
            detect_mime_type(Path::new("unknown.bin")),
            "application/octet-stream"
        );
        Ok(())
    }
}
