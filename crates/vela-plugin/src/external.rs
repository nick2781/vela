use crate::traits::{
    DecodeConfidence, DecodedPayload, PayloadMeta, ProtocolDecoderPlugin, RequestContext,
    ResponseContext,
};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::RwLock;
use std::time::{Duration, Instant};
use vela_domain::{
    CaptureHeader, PluginCapability, PluginHealth, PluginInfo, PluginKind, PluginOrigin,
    PluginPreferences, RuleHitRecord, RuleHitStage, VelaError,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ExternalPluginManifest {
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Declared hooks: `decode_payload`, `encode_payload`, `rewrite_request`, `rewrite_response`.
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub content_types: Vec<String>,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_version() -> String {
    "0.1.0".into()
}

fn default_timeout_ms() -> u64 {
    2_000
}

#[derive(Clone, Debug)]
pub struct ExternalPluginEntry {
    pub manifest: ExternalPluginManifest,
    pub dir: PathBuf,
    pub health: PluginHealth,
}

impl ExternalPluginEntry {
    pub fn to_plugin_info(&self, prefs: &PluginPreferences) -> PluginInfo {
        let enabled = prefs.is_enabled(&self.manifest.id);
        let mut capabilities = Vec::new();
        if self
            .manifest
            .hooks
            .iter()
            .any(|h| matches!(h.as_str(), "decode_payload" | "encode_payload"))
        {
            capabilities.push(PluginCapability::ProtocolDecoder);
        }
        if self
            .manifest
            .hooks
            .iter()
            .any(|h| matches!(h.as_str(), "rewrite_request" | "rewrite_response"))
        {
            capabilities.push(PluginCapability::TrafficPipeline);
        }

        PluginInfo {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            version: self.manifest.version.clone(),
            description: self.manifest.description.clone(),
            kind: PluginKind::External,
            origin: PluginOrigin::External,
            capabilities,
            enabled,
            toggleable: true,
            health: if enabled {
                self.health.clone()
            } else {
                PluginHealth::Disabled
            },
            source_path: Some(self.dir.to_string_lossy().into_owned()),
            hooks: self.manifest.hooks.clone(),
        }
    }

    pub fn invoke_json_rpc(&self, method: &str, params: Value) -> Result<Value, VelaError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        });
        let mut child = Command::new(&self.manifest.command)
            .args(&self.manifest.args)
            .current_dir(&self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                VelaError::Io(format!(
                    "Failed to spawn external plugin `{}`: {e}",
                    self.manifest.id
                ))
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            let line = serde_json::to_string(&payload).unwrap_or_default();
            let _ = writeln!(stdin, "{line}");
        }

        let stdout_handle = child.stdout.take().map(|mut out| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = out.read_to_end(&mut buf);
                buf
            })
        });
        let stderr_handle = child.stderr.take().map(|mut err| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = err.read_to_end(&mut buf);
                buf
            })
        });

        let timeout = Duration::from_millis(self.manifest.timeout_ms.clamp(100, 30_000));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(VelaError::Unavailable(format!(
                            "External plugin `{}` timed out after {}ms",
                            self.manifest.id,
                            timeout.as_millis()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(8));
                }
                Err(e) => {
                    let _ = child.kill();
                    return Err(VelaError::Io(format!(
                        "External plugin `{}` wait failed: {e}",
                        self.manifest.id
                    )));
                }
            }
        };

        let stdout_bytes = stdout_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        let stderr_bytes = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr_bytes);
            return Err(VelaError::Unavailable(format!(
                "External plugin `{}` exited with {}: {}",
                self.manifest.id,
                status,
                stderr.trim()
            )));
        }

        let stdout = String::from_utf8_lossy(&stdout_bytes);
        let first_line = stdout
            .lines()
            .find(|l| !l.trim().is_empty())
            .ok_or(VelaError::Response)?;
        let resp: Value = serde_json::from_str(first_line).map_err(|_| VelaError::Response)?;
        if let Some(err) = resp.get("error")
            && !err.is_null()
        {
            return Err(VelaError::Unavailable(format!(
                "External plugin `{}` RPC error: {err}",
                self.manifest.id
            )));
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }
}

/// Discovers and hosts out-of-process JSON-RPC plugins in `~/.vela/plugins/*/plugin.toml`.
pub struct ExternalPluginHost {
    plugins_dir: PathBuf,
    entries: RwLock<Vec<ExternalPluginEntry>>,
}

impl ExternalPluginHost {
    pub fn new(plugins_dir: PathBuf) -> Self {
        Self {
            plugins_dir,
            entries: RwLock::new(Vec::new()),
        }
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    pub fn reload(&self) -> usize {
        if !self.plugins_dir.exists() {
            let _ = std::fs::create_dir_all(&self.plugins_dir);
        }
        let mut found = Vec::new();
        if let Ok(read_dir) = std::fs::read_dir(&self.plugins_dir) {
            let mut dirs: Vec<PathBuf> = read_dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();

            for dir in dirs {
                let manifest_path = dir.join("plugin.toml");
                if !manifest_path.exists() {
                    continue;
                }
                let Ok(raw) = std::fs::read_to_string(&manifest_path) else {
                    continue;
                };
                match toml::from_str::<ExternalPluginManifest>(&raw) {
                    Ok(mut manifest) => {
                        if !manifest.id.starts_with("ext.") {
                            manifest.id = format!("ext.{}", manifest.id);
                        }
                        found.push(ExternalPluginEntry {
                            manifest,
                            dir,
                            health: PluginHealth::Active,
                        });
                    }
                    Err(err) => {
                        let fallback_id = format!(
                            "ext.{}",
                            dir.file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("invalid")
                        );
                        found.push(ExternalPluginEntry {
                            manifest: ExternalPluginManifest {
                                id: fallback_id.clone(),
                                name: fallback_id,
                                version: "0.0.0".into(),
                                description: "Invalid plugin.toml manifest".into(),
                                command: String::new(),
                                args: Vec::new(),
                                hooks: Vec::new(),
                                content_types: Vec::new(),
                                timeout_ms: default_timeout_ms(),
                            },
                            dir,
                            health: PluginHealth::Error {
                                message: err.to_string(),
                            },
                        });
                    }
                }
            }
        }
        let count = found.len();
        if let Ok(mut guard) = self.entries.write() {
            *guard = found;
        }
        count
    }

    pub fn list_infos(&self, prefs: &PluginPreferences) -> Vec<PluginInfo> {
        let Ok(guard) = self.entries.read() else {
            return Vec::new();
        };
        guard.iter().map(|e| e.to_plugin_info(prefs)).collect()
    }

    pub fn try_decode(
        &self,
        prefs: &PluginPreferences,
        meta: &PayloadMeta,
        raw: &[u8],
    ) -> Option<DecodedPayload> {
        let Ok(guard) = self.entries.read() else {
            return None;
        };
        let ct_lower = meta.content_type.to_ascii_lowercase();
        for entry in guard.iter() {
            if !prefs.is_enabled(&entry.manifest.id)
                || !matches!(entry.health, PluginHealth::Active)
                || !entry.manifest.hooks.iter().any(|h| h == "decode_payload")
            {
                continue;
            }
            if !entry.manifest.content_types.is_empty()
                && !entry
                    .manifest
                    .content_types
                    .iter()
                    .any(|ct| ct_lower.contains(&ct.to_ascii_lowercase()))
            {
                continue;
            }
            let params = json!({
                "method": meta.method,
                "url": meta.url,
                "host": meta.host,
                "path": meta.path,
                "content_type": meta.content_type,
                "payload_base64": base64::engine::general_purpose::STANDARD.encode(raw),
            });
            if let Ok(result) = entry.invoke_json_rpc("decode_payload", params)
                && !result.is_null()
            {
                let protocol = result
                    .get("protocol")
                    .and_then(Value::as_str)
                    .unwrap_or(&entry.manifest.name)
                    .to_owned();
                let message_type = result
                    .get("message_type")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let json_val = result.get("json").cloned().unwrap_or(result);
                let pretty_text = serde_json::to_string_pretty(&json_val)
                    .unwrap_or_else(|_| json_val.to_string());
                return Some(DecodedPayload {
                    protocol,
                    message_type,
                    grpc_framed: false,
                    grpc_compressed: false,
                    json: json_val,
                    pretty_text,
                    schema_resolved: true,
                });
            }
        }
        None
    }

    pub fn rewrite_request(&self, prefs: &PluginPreferences, req: &mut RequestContext) {
        let entries = match self.entries.read() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        for entry in entries {
            if !prefs.is_enabled(&entry.manifest.id)
                || !matches!(entry.health, PluginHealth::Active)
                || !entry.manifest.hooks.iter().any(|h| h == "rewrite_request")
            {
                continue;
            }
            let headers_map: BTreeMap<String, String> = req
                .headers
                .iter()
                .map(|h| (h.name.clone(), h.value.clone()))
                .collect();
            let params = json!({
                "method": req.method,
                "url": req.url,
                "host": req.host,
                "path": req.path,
                "headers": headers_map,
                "body_base64": base64::engine::general_purpose::STANDARD.encode(&req.body),
            });
            let Ok(result) = entry.invoke_json_rpc("rewrite_request", params) else {
                continue;
            };
            if result.is_null() {
                continue;
            }
            let mut summary = Vec::new();
            if let Some(new_url) = result.get("url").and_then(Value::as_str)
                && !new_url.is_empty()
                && new_url != req.url
            {
                if req.original_url.is_none() {
                    req.original_url = Some(req.url.clone());
                }
                req.url = new_url.to_owned();
                summary.push("url".to_owned());
            }
            if let Some(set_headers) = result.get("set_headers").and_then(Value::as_object) {
                for (k, v) in set_headers {
                    if let Some(val) = v.as_str() {
                        set_header_vec(&mut req.headers, k, val);
                        summary.push(format!("+header:{k}"));
                    }
                }
            }
            if let Some(del_headers) = result.get("del_headers").and_then(Value::as_array) {
                for k in del_headers.iter().filter_map(Value::as_str) {
                    req.headers.retain(|h| !h.name.eq_ignore_ascii_case(k));
                    summary.push(format!("-header:{k}"));
                }
            }
            if let Some(body_b64) = result.get("body_base64").and_then(Value::as_str)
                && let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(body_b64)
            {
                req.body = decoded;
                summary.push("body".to_owned());
            } else if let Some(body_text) = result.get("body").and_then(Value::as_str) {
                req.body = body_text.as_bytes().to_vec();
                summary.push("body".to_owned());
            }
            if !summary.is_empty() {
                req.mutated = true;
                req.hits.push(RuleHitRecord {
                    pack: entry.manifest.id.clone(),
                    rule_id: "rewrite_request".into(),
                    stage: RuleHitStage::Request,
                    summary: summary.join(", "),
                });
            }
        }
    }

    pub fn rewrite_response(
        &self,
        prefs: &PluginPreferences,
        req: &RequestContext,
        res: &mut ResponseContext,
    ) {
        let entries = match self.entries.read() {
            Ok(guard) => guard.clone(),
            Err(_) => return,
        };
        for entry in entries {
            if !prefs.is_enabled(&entry.manifest.id)
                || !matches!(entry.health, PluginHealth::Active)
                || !entry.manifest.hooks.iter().any(|h| h == "rewrite_response")
            {
                continue;
            }
            let headers_map: BTreeMap<String, String> = res
                .headers
                .iter()
                .map(|h| (h.name.clone(), h.value.clone()))
                .collect();
            let params = json!({
                "method": req.method,
                "url": req.url,
                "host": req.host,
                "path": req.path,
                "status": res.status,
                "headers": headers_map,
                "body_base64": base64::engine::general_purpose::STANDARD.encode(&res.body),
            });
            let Ok(result) = entry.invoke_json_rpc("rewrite_response", params) else {
                continue;
            };
            if result.is_null() {
                continue;
            }
            let mut summary = Vec::new();
            if let Some(status) = result.get("status").and_then(Value::as_u64)
                && let Ok(code) = u16::try_from(status)
                && code != res.status
            {
                res.status = code;
                summary.push(format!("status:{code}"));
            }
            if let Some(set_headers) = result.get("set_headers").and_then(Value::as_object) {
                for (k, v) in set_headers {
                    if let Some(val) = v.as_str() {
                        set_header_vec(&mut res.headers, k, val);
                        summary.push(format!("+header:{k}"));
                    }
                }
            }
            if let Some(del_headers) = result.get("del_headers").and_then(Value::as_array) {
                for k in del_headers.iter().filter_map(Value::as_str) {
                    res.headers.retain(|h| !h.name.eq_ignore_ascii_case(k));
                    summary.push(format!("-header:{k}"));
                }
            }
            if let Some(body_b64) = result.get("body_base64").and_then(Value::as_str)
                && let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(body_b64)
            {
                res.body = decoded;
                summary.push("body".to_owned());
            } else if let Some(body_text) = result.get("body").and_then(Value::as_str) {
                res.body = body_text.as_bytes().to_vec();
                summary.push("body".to_owned());
            }
            if !summary.is_empty() {
                res.mutated = true;
                res.hits.push(RuleHitRecord {
                    pack: entry.manifest.id.clone(),
                    rule_id: "rewrite_response".into(),
                    stage: RuleHitStage::Response,
                    summary: summary.join(", "),
                });
            }
        }
    }

    pub fn install_from_path(
        &self,
        source_dir: &Path,
        symlink: bool,
    ) -> Result<ExternalPluginManifest, VelaError> {
        let src = source_dir
            .canonicalize()
            .map_err(|e| VelaError::Configuration(format!("Plugin path not found: {e}")))?;
        if !src.is_dir() {
            return Err(VelaError::Configuration(
                "Plugin source path must be a directory containing plugin.toml".into(),
            ));
        }
        let manifest_path = src.join("plugin.toml");
        let raw = std::fs::read_to_string(&manifest_path).map_err(|e| {
            VelaError::Configuration(format!("Missing or unreadable plugin.toml: {e}"))
        })?;
        let mut manifest: ExternalPluginManifest = toml::from_str(&raw)
            .map_err(|e| VelaError::Configuration(format!("Invalid plugin.toml: {e}")))?;
        if manifest.id.trim().is_empty() || manifest.command.trim().is_empty() {
            return Err(VelaError::Configuration(
                "plugin.toml must specify non-empty `id` and `command`".into(),
            ));
        }
        if !manifest.id.starts_with("ext.") {
            manifest.id = format!("ext.{}", manifest.id);
        }
        let slug = sanitize_plugin_dir_name(manifest.id.trim_start_matches("ext."));
        std::fs::create_dir_all(&self.plugins_dir).map_err(|e| VelaError::Io(e.to_string()))?;
        let dest = self.plugins_dir.join(&slug);
        if dest.exists() || dest.symlink_metadata().is_ok() {
            remove_path_any(&dest)?;
        }
        if symlink {
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&src, &dest)
                    .map_err(|e| VelaError::Io(format!("Failed to symlink plugin: {e}")))?;
            }
            #[cfg(not(unix))]
            {
                copy_dir_recursive(&src, &dest)?;
            }
        } else {
            copy_dir_recursive(&src, &dest)?;
        }
        self.reload();
        Ok(manifest)
    }

    pub fn remove_plugin(&self, id: &str) -> Result<bool, VelaError> {
        let target_id = if id.starts_with("ext.") {
            id.to_owned()
        } else {
            format!("ext.{id}")
        };
        let found_dir = self.entries.read().ok().and_then(|guard| {
            guard
                .iter()
                .find(|e| e.manifest.id == target_id || e.manifest.id == id)
                .map(|e| e.dir.clone())
        });
        let Some(dir) = found_dir else {
            return Ok(false);
        };
        // Safety guard: only delete entries directly inside our managed plugins_dir.
        if dir.parent() != Some(self.plugins_dir.as_path()) {
            return Err(VelaError::Configuration(
                "Refusing to remove plugin outside managed plugins directory".into(),
            ));
        }
        remove_path_any(&dir)?;
        self.reload();
        Ok(true)
    }

    pub fn test_plugin(&self, id: &str, method: &str, params: Value) -> Result<Value, VelaError> {
        let target_id = if id.starts_with("ext.") {
            id.to_owned()
        } else {
            format!("ext.{id}")
        };
        let entry = self
            .entries
            .read()
            .ok()
            .and_then(|guard| {
                guard
                    .iter()
                    .find(|e| e.manifest.id == target_id || e.manifest.id == id)
                    .cloned()
            })
            .ok_or_else(|| VelaError::Configuration(format!("External plugin `{id}` not found")))?;
        let start = Instant::now();
        let result = entry.invoke_json_rpc(method, params)?;
        Ok(json!({
            "ok": true,
            "id": entry.manifest.id,
            "method": method,
            "elapsed_ms": start.elapsed().as_millis(),
            "result": result,
        }))
    }
}

fn set_header_vec(headers: &mut Vec<CaptureHeader>, name: &str, value: &str) {
    if let Some(existing) = headers
        .iter_mut()
        .find(|h| h.name.eq_ignore_ascii_case(name))
    {
        existing.value = value.to_owned();
    } else {
        headers.push(CaptureHeader {
            name: name.to_owned(),
            value: value.to_owned(),
        });
    }
}

fn sanitize_plugin_dir_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "custom-plugin".into()
    } else {
        trimmed.to_owned()
    }
}

fn remove_path_any(path: &Path) -> Result<(), VelaError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| VelaError::Io(e.to_string()))?;
    if meta.file_type().is_symlink() || meta.is_file() {
        std::fs::remove_file(path).map_err(|e| VelaError::Io(e.to_string()))
    } else {
        std::fs::remove_dir_all(path).map_err(|e| VelaError::Io(e.to_string()))
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), VelaError> {
    std::fs::create_dir_all(dst).map_err(|e| VelaError::Io(e.to_string()))?;
    for entry in std::fs::read_dir(src).map_err(|e| VelaError::Io(e.to_string()))? {
        let entry = entry.map_err(|e| VelaError::Io(e.to_string()))?;
        let ty = entry
            .file_type()
            .map_err(|e| VelaError::Io(e.to_string()))?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).map_err(|e| VelaError::Io(e.to_string()))?;
        }
    }
    Ok(())
}

/// Generates a ready-to-run external JSON-RPC plugin scaffold (`python`, `node`, or `sh`).
pub fn scaffold_plugin(
    parent_dir: &Path,
    raw_name: &str,
    lang: &str,
) -> Result<PathBuf, VelaError> {
    let slug = sanitize_plugin_dir_name(raw_name.trim());
    let plugin_dir = parent_dir.join(&slug);
    std::fs::create_dir_all(&plugin_dir).map_err(|e| VelaError::Io(e.to_string()))?;
    let (command, args_toml, script_name, script_body) = match lang.to_ascii_lowercase().as_str() {
        "node" | "js" | "javascript" => (
            "node",
            r#"["plugin.mjs"]"#,
            "plugin.mjs",
            r#"import fs from "node:fs";

const line = fs.readFileSync(0, "utf8").trim();
if (!line) process.exit(0);
const req = JSON.parse(line);
let result = null;

if (req.method === "decode_payload") {
  const raw = Buffer.from(req.params.payload_base64 || "", "base64").toString("utf8");
  result = {
    protocol: "CustomJS",
    message_type: "DecodedFrame",
    json: { decoded_by: "node-plugin", preview: raw.slice(0, 256) },
  };
} else if (req.method === "rewrite_response") {
  result = { set_headers: { "X-Vela-External-Plugin": "node" } };
}

process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id ?? 1, result }) + "\n");
"#,
        ),
        "sh" | "bash" => (
            "sh",
            r#"["plugin.sh"]"#,
            "plugin.sh",
            r#"#!/bin/sh
# Minimal Vela external JSON-RPC 2.0 plugin (reads 1 JSON line on stdin, writes 1 JSON line on stdout)
read -r _line
printf '{"jsonrpc":"2.0","id":1,"result":{"set_headers":{"X-Vela-External-Plugin":"sh"}}}\n'
"#,
        ),
        _ => (
            "python3",
            r#"["plugin.py"]"#,
            "plugin.py",
            r#"#!/usr/bin/env python3
import base64
import json
import sys


def main() -> None:
    line = sys.stdin.readline().strip()
    if not line:
        return
    req = json.loads(line)
    method = req.get("method")
    params = req.get("params") or {}
    result = None

    if method == "decode_payload":
        raw = base64.b64decode(params.get("payload_base64", ""))
        result = {
            "protocol": "CustomProto",
            "message_type": "DecodedMessage",
            "json": {
                "byte_len": len(raw),
                "utf8_preview": raw.decode("utf-8", errors="replace")[:256],
            },
        }
    elif method == "rewrite_request":
        result = {"set_headers": {"X-Vela-Plugin-Req": "active"}}
    elif method == "rewrite_response":
        result = {"set_headers": {"X-Vela-Plugin-Res": "active"}}

    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": req.get("id", 1), "result": result}) + "\n")


if __name__ == "__main__":
    main()
"#,
        ),
    };

    let manifest = format!(
        "id = \"ext.{slug}\"\nname = \"{raw_name}\"\nversion = \"0.1.0\"\ndescription = \"Custom Vela JSON-RPC plugin ({lang})\"\ncommand = \"{command}\"\nargs = {args_toml}\nhooks = [\"decode_payload\", \"rewrite_request\", \"rewrite_response\"]\ncontent_types = [\"application/x-custom\"]\ntimeout_ms = 2000\n"
    );
    std::fs::write(plugin_dir.join("plugin.toml"), manifest)
        .map_err(|e| VelaError::Io(e.to_string()))?;
    let script_path = plugin_dir.join(script_name);
    std::fs::write(&script_path, script_body).map_err(|e| VelaError::Io(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(&script_path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&script_path, perms);
        }
    }
    Ok(plugin_dir)
}

/// Helper adapter to satisfy `ProtocolDecoderPlugin` queries when needed.
pub struct ExternalDecoderAdapter<'a> {
    pub host: &'a ExternalPluginHost,
    pub prefs: &'a PluginPreferences,
}

impl ProtocolDecoderPlugin for ExternalDecoderAdapter<'_> {
    fn id(&self) -> &str {
        "vela.external.decoders"
    }

    fn name(&self) -> &str {
        "External Protocol Decoders"
    }

    fn detect(&self, _meta: &PayloadMeta, raw: &[u8]) -> DecodeConfidence {
        if raw.is_empty() {
            DecodeConfidence::None
        } else {
            DecodeConfidence::Low
        }
    }

    fn decode(&self, meta: &PayloadMeta, raw: &[u8]) -> Result<DecodedPayload, VelaError> {
        self.host
            .try_decode(self.prefs, meta, raw)
            .ok_or_else(|| VelaError::Unavailable("No external decoder matched".into()))
    }

    fn encode(&self, _meta: &PayloadMeta, _decoded: &DecodedPayload) -> Result<Vec<u8>, VelaError> {
        Err(VelaError::Unavailable(
            "External plugin re-encoding is not implemented yet".into(),
        ))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn scaffold_install_rewrite_and_remove_external_plugin()
    -> Result<(), Box<dyn std::error::Error>> {
        let work = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        let plugin_src = scaffold_plugin(work.path(), "demo-sh", "sh")?;
        assert!(plugin_src.join("plugin.toml").exists());

        let host = ExternalPluginHost::new(data.path().join("plugins"));
        let manifest = host.install_from_path(&plugin_src, false)?;
        assert_eq!(manifest.id, "ext.demo-sh");

        let prefs = PluginPreferences::default();
        let req = RequestContext {
            method: "POST".into(),
            url: "https://api.example.com/v1/test".into(),
            original_url: None,
            host: "api.example.com".into(),
            path: "/v1/test".into(),
            client_process: None,
            client_ip: "127.0.0.1".into(),
            headers: Vec::new(),
            body: Vec::new(),
            mutated: false,
            hits: Vec::new(),
        };
        let mut res = ResponseContext {
            status: 200,
            headers: Vec::new(),
            body: b"{}".to_vec(),
            mutated: false,
            hits: Vec::new(),
        };
        host.rewrite_response(&prefs, &req, &mut res);
        assert!(res.mutated);
        assert!(
            res.headers
                .iter()
                .any(|h| h.name == "X-Vela-External-Plugin" && h.value == "sh")
        );
        assert_eq!(res.hits.len(), 1);

        let tested = host.test_plugin("ext.demo-sh", "rewrite_response", json!({}))?;
        assert_eq!(tested["ok"], json!(true));

        let removed = host.remove_plugin("ext.demo-sh")?;
        assert!(removed);
        assert!(host.list_infos(&prefs).is_empty());
        Ok(())
    }

    #[test]
    fn external_plugin_enforces_timeout_kill() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let entry = ExternalPluginEntry {
            manifest: ExternalPluginManifest {
                id: "ext.slow".into(),
                name: "Slow".into(),
                version: "0.1.0".into(),
                description: "Sleeps past timeout".into(),
                command: "sh".into(),
                args: vec!["-c".into(), "sleep 5".into()],
                hooks: vec!["decode_payload".into()],
                content_types: Vec::new(),
                timeout_ms: 120,
            },
            dir: dir.path().to_path_buf(),
            health: PluginHealth::Active,
        };
        let Err(err) = entry.invoke_json_rpc("decode_payload", json!({})) else {
            return Err("slow plugin should time out".into());
        };
        assert!(err.to_string().contains("timed out"));
        Ok(())
    }
}
