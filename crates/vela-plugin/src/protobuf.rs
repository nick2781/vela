use crate::matcher::{CompiledMatcher, MatchTarget};
use crate::traits::{
    DecodeConfidence, DecodedPayload, PayloadDirection, PayloadMeta, ProtocolDecoderPlugin,
    resolve_relative_path,
};
use base64::Engine as _;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use prost_reflect::prost::Message as _;
use prost_reflect::{DescriptorPool, DynamicMessage, Kind, MessageDescriptor, SerializeOptions};
use serde_json::{Map, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use vela_domain::{PLUGIN_PROTOBUF, ProtoMethodInfo, ProtobufConfig, VelaError};

struct CompiledEndpointMapping {
    matcher: CompiledMatcher,
    request_type: Option<String>,
    response_type: Option<String>,
}

struct ProtobufState {
    config: ProtobufConfig,
    pool: DescriptorPool,
    loaded_files: usize,
    message_types: usize,
    mappings: Vec<CompiledEndpointMapping>,
    last_error: Option<String>,
}

impl Default for ProtobufState {
    fn default() -> Self {
        Self {
            config: ProtobufConfig::default(),
            pool: DescriptorPool::new(),
            loaded_files: 0,
            message_types: 0,
            mappings: Vec::new(),
            last_error: None,
        }
    }
}

/// First-class Protobuf / gRPC / HTTP+Protobuf protocol decoder & encoder plugin.
pub struct ProtobufDecoderPlugin {
    state: RwLock<ProtobufState>,
}

impl Default for ProtobufDecoderPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl ProtobufDecoderPlugin {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(ProtobufState::default()),
        }
    }

    pub fn stats(&self) -> (ProtobufConfig, usize, usize, Option<String>) {
        let Ok(guard) = self.state.read() else {
            return (
                ProtobufConfig::default(),
                0,
                0,
                Some("lock poisoned".into()),
            );
        };
        (
            guard.config.clone(),
            guard.loaded_files,
            guard.message_types,
            guard.last_error.clone(),
        )
    }

    pub fn schema_inventory(&self) -> (Vec<String>, Vec<String>) {
        let Ok(guard) = self.state.read() else {
            return (Vec::new(), Vec::new());
        };
        let mut services = Vec::new();
        for svc in guard.pool.services() {
            for method in svc.methods() {
                services.push(format!("{}/{}", svc.full_name(), method.name()));
            }
        }
        services.sort();
        let mut messages: Vec<String> = guard
            .pool
            .all_messages()
            .map(|m| m.full_name().to_owned())
            .collect();
        messages.sort();
        (services, messages)
    }

    pub fn list_grpc_methods(&self) -> Vec<ProtoMethodInfo> {
        let Ok(guard) = self.state.read() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for svc in guard.pool.services() {
            for method in svc.methods() {
                let input = method.input();
                let output = method.output();
                let sample_val = sample_message_json(&input, 0);
                let sample_request_json =
                    serde_json::to_string_pretty(&sample_val).unwrap_or_else(|_| "{}".into());
                out.push(ProtoMethodInfo {
                    service: svc.full_name().to_owned(),
                    method: method.name().to_owned(),
                    full_path: format!("/{}/{}", svc.full_name(), method.name()),
                    input_type: input.full_name().to_owned(),
                    output_type: output.full_name().to_owned(),
                    sample_request_json,
                });
            }
        }
        out.sort_by(|a, b| a.full_path.cmp(&b.full_path));
        out
    }

    pub fn encode_grpc_request(
        &self,
        service: &str,
        method: &str,
        body_json: &str,
    ) -> Result<Vec<u8>, VelaError> {
        let clean_service = service
            .trim()
            .trim_start_matches('/')
            .trim_start_matches('.');
        let clean_method = method.trim().trim_start_matches('/');
        if clean_service.is_empty() || clean_method.is_empty() {
            return Err(VelaError::Configuration(
                "gRPC service and method names must be non-empty".into(),
            ));
        }
        let guard = self
            .state
            .read()
            .map_err(|_| VelaError::Unavailable("Protobuf state lock poisoned".into()))?;
        let trimmed_json = body_json.trim();
        let effective_json = if trimmed_json.is_empty() {
            "{}"
        } else {
            trimmed_json
        };
        let method_desc = guard
            .pool
            .get_service_by_name(clean_service)
            .and_then(|svc| svc.methods().find(|m| m.name() == clean_method));

        let Some(m) = method_desc else {
            if effective_json == "{}" {
                return wrap_grpc_frame(&[], false);
            }
            return Err(VelaError::Configuration(format!(
                "gRPC method `{clean_service}/{clean_method}` not found in loaded `.proto` schemas"
            )));
        };

        let input_desc = m.input();
        let mut de = serde_json::Deserializer::from_str(effective_json);
        let msg = DynamicMessage::deserialize(input_desc.clone(), &mut de).map_err(|e| {
            VelaError::Configuration(format!(
                "Failed to encode JSON for `{}`: {e}",
                input_desc.full_name()
            ))
        })?;
        wrap_grpc_frame(&msg.encode_to_vec(), false)
    }

    pub fn decode_grpc_response(
        &self,
        service: &str,
        method: &str,
        frame_bytes: &[u8],
    ) -> Result<String, VelaError> {
        let (payload, _, _) = unwrap_grpc_frame(frame_bytes)?;
        let clean_service = service
            .trim()
            .trim_start_matches('/')
            .trim_start_matches('.');
        let clean_method = method.trim().trim_start_matches('/');
        let guard = self
            .state
            .read()
            .map_err(|_| VelaError::Unavailable("Protobuf state lock poisoned".into()))?;

        if let Some(m) = guard
            .pool
            .get_service_by_name(clean_service)
            .and_then(|svc| svc.methods().find(|m| m.name() == clean_method))
        {
            let output_desc = m.output();
            let msg =
                DynamicMessage::decode(output_desc.clone(), payload.as_slice()).map_err(|e| {
                    VelaError::Configuration(format!(
                        "Failed to decode gRPC response `{}`: {e}",
                        output_desc.full_name()
                    ))
                })?;
            let opts = SerializeOptions::new()
                .stringify_64_bit_integers(false)
                .skip_default_fields(false);
            let json = msg
                .serialize_with_options(serde_json::value::Serializer, &opts)
                .map_err(|e| {
                    VelaError::Configuration(format!("Protobuf JSON serialization failed: {e}"))
                })?;
            return Ok(serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string()));
        }

        if payload.is_empty() {
            return Ok("{}".into());
        }
        let json = decode_raw_protobuf_wire(&payload, 0)?;
        Ok(serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string()))
    }

    pub fn decode_by_type(
        &self,
        message_type: Option<&str>,
        raw: &[u8],
    ) -> Result<DecodedPayload, VelaError> {
        let (payload, grpc_compressed, grpc_framed) = match unwrap_grpc_frame(raw) {
            Ok((inner, compressed, framed)) => (inner, compressed, framed),
            Err(_) => (raw.to_vec(), false, false),
        };
        let guard = self
            .state
            .read()
            .map_err(|_| VelaError::Unavailable("Protobuf state lock poisoned".into()))?;
        if let Some(ty) = message_type.map(str::trim).filter(|s| !s.is_empty()) {
            let clean = ty.trim_start_matches('.');
            let desc = guard.pool.get_message_by_name(clean).ok_or_else(|| {
                VelaError::Configuration(format!(
                    "Protobuf message type `{clean}` not found in compiled schemas"
                ))
            })?;
            let dynamic = DynamicMessage::decode(desc.clone(), payload.as_slice())
                .map_err(|e| VelaError::Configuration(format!("Protobuf decode error: {e}")))?;
            let json = serde_json::to_value(&dynamic)
                .map_err(|e| VelaError::Configuration(format!("Protobuf JSON error: {e}")))?;
            let pretty_text =
                serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
            return Ok(DecodedPayload {
                protocol: if grpc_framed { "gRPC" } else { "Protobuf" }.into(),
                message_type: Some(desc.full_name().to_owned()),
                grpc_framed,
                grpc_compressed,
                json,
                pretty_text,
                schema_resolved: true,
                plugin_id: Some(vela_domain::PLUGIN_PROTOBUF.into()),
                plugin_name: Some("Protobuf / RPC Decoder".into()),
            });
        }
        let json = decode_raw_protobuf_wire(&payload, 0)?;
        let pretty_text = serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
        Ok(DecodedPayload {
            protocol: if grpc_framed { "gRPC" } else { "Protobuf" }.into(),
            message_type: None,
            grpc_framed,
            grpc_compressed,
            json,
            pretty_text,
            schema_resolved: false,
            plugin_id: Some(vela_domain::PLUGIN_PROTOBUF.into()),
            plugin_name: Some("Protobuf / RPC Decoder".into()),
        })
    }

    pub fn load_config(
        &self,
        config: ProtobufConfig,
        base_dir: Option<&Path>,
    ) -> Result<(usize, usize), VelaError> {
        let mut compiled_mappings = Vec::with_capacity(config.mappings.len());
        for m in &config.mappings {
            compiled_mappings.push(CompiledEndpointMapping {
                matcher: CompiledMatcher::compile(&m.matcher)?,
                request_type: m.request_type.clone(),
                response_type: m.response_type.clone(),
            });
        }

        let include_dirs: Vec<PathBuf> = config
            .include_dirs
            .iter()
            .map(|d| resolve_relative_path(base_dir, d))
            .filter(|p| p.exists())
            .collect();

        let proto_files = collect_proto_files(&include_dirs, &config.files, base_dir);

        let (pool, loaded_files, message_types, last_error) = if proto_files.is_empty() {
            (DescriptorPool::new(), 0, 0, None)
        } else {
            match compile_proto_pool(&include_dirs, &proto_files) {
                Ok(pool) => {
                    let files = pool.files().count();
                    let msgs = pool.all_messages().count();
                    (pool, files, msgs, None)
                }
                Err(err) => {
                    let msg = err.to_string();
                    if let Ok(mut guard) = self.state.write() {
                        guard.config = config;
                        guard.mappings = compiled_mappings;
                        guard.last_error = Some(msg.clone());
                    }
                    return Err(err);
                }
            }
        };

        if let Ok(mut guard) = self.state.write() {
            guard.config = config;
            guard.pool = pool;
            guard.loaded_files = loaded_files;
            guard.message_types = message_types;
            guard.mappings = compiled_mappings;
            guard.last_error = last_error;
        }
        Ok((loaded_files, message_types))
    }

    fn resolve_descriptor(state: &ProtobufState, meta: &PayloadMeta) -> Option<MessageDescriptor> {
        let target = MatchTarget {
            method: &meta.method,
            url: &meta.url,
            host: &meta.host,
            path: &meta.path,
            status: None,
            process: None,
            client_ip: "",
            headers: &meta.headers,
            body: "",
        };

        // 1. Check explicit HTTP+Protobuf endpoint mappings first.
        for mapping in &state.mappings {
            if mapping.matcher.matches(&target) {
                let type_name = match meta.direction {
                    Some(PayloadDirection::Request) => mapping.request_type.as_deref(),
                    Some(PayloadDirection::Response) | None => mapping.response_type.as_deref(),
                };
                if let Some(name) = type_name
                    && let Some(desc) = state.pool.get_message_by_name(name.trim_start_matches('.'))
                {
                    return Some(desc);
                }
            }
        }

        // 2. Auto-resolve standard gRPC paths: `/<package>.<Service>/<Method>`.
        let clean_path = meta
            .path
            .split('?')
            .next()
            .unwrap_or(&meta.path)
            .trim_start_matches('/');
        if let Some((service_full, method_name)) = clean_path.split_once('/')
            && !service_full.is_empty()
            && !method_name.is_empty()
            && let Some(service) = state.pool.get_service_by_name(service_full)
            && let Some(method) = service.methods().find(|m| m.name() == method_name)
        {
            return Some(match meta.direction {
                Some(PayloadDirection::Request) => method.input(),
                Some(PayloadDirection::Response) | None => method.output(),
            });
        }

        None
    }
}

impl ProtocolDecoderPlugin for ProtobufDecoderPlugin {
    fn id(&self) -> &str {
        PLUGIN_PROTOBUF
    }

    fn name(&self) -> &str {
        "Protobuf / gRPC Decoder"
    }

    fn detect(&self, meta: &PayloadMeta, raw: &[u8]) -> DecodeConfidence {
        if raw.is_empty() {
            return DecodeConfidence::None;
        }
        let ct = meta.content_type.to_ascii_lowercase();
        if ct.contains("application/grpc") {
            return DecodeConfidence::High;
        }
        if ct.contains("protobuf") || ct.contains("x-protobuf") {
            return DecodeConfidence::High;
        }
        if let Ok(guard) = self.state.read()
            && Self::resolve_descriptor(&guard, meta).is_some()
        {
            return DecodeConfidence::High;
        }
        // Heuristic for octet-stream when payload parses cleanly as protobuf wire format.
        if ct.contains("octet-stream") && decode_raw_protobuf_wire(raw, 0).is_ok() {
            return DecodeConfidence::Low;
        }
        DecodeConfidence::None
    }

    fn decode(&self, meta: &PayloadMeta, raw: &[u8]) -> Result<DecodedPayload, VelaError> {
        let ct = meta.content_type.to_ascii_lowercase();
        let is_grpc = ct.contains("application/grpc");

        let (payload_bytes, grpc_framed, grpc_compressed) = if is_grpc {
            unwrap_grpc_frame(raw)?
        } else {
            (raw.to_vec(), false, false)
        };

        let protocol = if is_grpc { "gRPC" } else { "Protobuf" }.to_owned();

        let descriptor = self
            .state
            .read()
            .ok()
            .and_then(|guard| Self::resolve_descriptor(&guard, meta));

        if let Some(desc) = descriptor {
            let msg =
                DynamicMessage::decode(desc.clone(), payload_bytes.as_slice()).map_err(|e| {
                    VelaError::Configuration(format!(
                        "Protobuf decode failed for `{}`: {e}",
                        desc.full_name()
                    ))
                })?;
            let opts = SerializeOptions::new()
                .stringify_64_bit_integers(false)
                .skip_default_fields(false);
            let json = msg
                .serialize_with_options(serde_json::value::Serializer, &opts)
                .map_err(|e| {
                    VelaError::Configuration(format!("Protobuf JSON serialization failed: {e}"))
                })?;
            let pretty_text =
                serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
            return Ok(DecodedPayload {
                protocol,
                message_type: Some(desc.full_name().to_owned()),
                grpc_framed,
                grpc_compressed,
                json,
                pretty_text,
                schema_resolved: true,
                plugin_id: Some(vela_domain::PLUGIN_PROTOBUF.into()),
                plugin_name: Some("Protobuf / RPC Decoder".into()),
            });
        }

        // Fallback: schema-less wire-format decoding so payloads are always inspectable.
        let json = decode_raw_protobuf_wire(&payload_bytes, 0)?;
        let pretty_text = serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
        Ok(DecodedPayload {
            protocol,
            message_type: None,
            grpc_framed,
            grpc_compressed,
            json,
            pretty_text,
            schema_resolved: false,
            plugin_id: Some(vela_domain::PLUGIN_PROTOBUF.into()),
            plugin_name: Some("Protobuf / RPC Decoder".into()),
        })
    }

    fn encode(&self, meta: &PayloadMeta, decoded: &DecodedPayload) -> Result<Vec<u8>, VelaError> {
        let guard = self
            .state
            .read()
            .map_err(|_| VelaError::Unavailable("Protobuf plugin lock poisoned".into()))?;
        let desc = decoded
            .message_type
            .as_deref()
            .and_then(|name| guard.pool.get_message_by_name(name.trim_start_matches('.')))
            .or_else(|| Self::resolve_descriptor(&guard, meta))
            .ok_or_else(|| {
                VelaError::Configuration(
                    "Cannot re-encode Protobuf payload without a matching `.proto` message descriptor"
                        .into(),
                )
            })?;

        let json_str = serde_json::to_string(&decoded.json).map_err(|e| {
            VelaError::Configuration(format!("Invalid JSON for Protobuf encode: {e}"))
        })?;
        let mut de = serde_json::Deserializer::from_str(&json_str);
        let msg = DynamicMessage::deserialize(desc.clone(), &mut de).map_err(|e| {
            VelaError::Configuration(format!(
                "Failed to encode JSON into Protobuf `{}`: {e}",
                desc.full_name()
            ))
        })?;
        let encoded = msg.encode_to_vec();
        if decoded.grpc_framed {
            wrap_grpc_frame(&encoded, decoded.grpc_compressed)
        } else {
            Ok(encoded)
        }
    }
}

fn sample_message_json(desc: &MessageDescriptor, depth: usize) -> Value {
    if depth >= 3 {
        return Value::Object(Map::new());
    }
    let mut obj = Map::new();
    for field in desc.fields() {
        let key = field.json_name().to_owned();
        let val = if field.is_map() {
            Value::Object(Map::new())
        } else if field.is_list() {
            Value::Array(Vec::new())
        } else {
            match field.kind() {
                Kind::Bool => Value::Bool(false),
                Kind::Int32
                | Kind::Int64
                | Kind::Sint32
                | Kind::Sint64
                | Kind::Sfixed32
                | Kind::Sfixed64
                | Kind::Uint32
                | Kind::Uint64
                | Kind::Fixed32
                | Kind::Fixed64 => Value::from(0),
                Kind::Float | Kind::Double => Value::from(0.0),
                Kind::String | Kind::Bytes => Value::String(String::new()),
                Kind::Enum(enum_desc) => enum_desc
                    .values()
                    .next()
                    .map(|v| Value::String(v.name().to_owned()))
                    .unwrap_or_else(|| Value::from(0)),
                Kind::Message(sub_desc) => sample_message_json(&sub_desc, depth + 1),
            }
        };
        obj.insert(key, val);
    }
    Value::Object(obj)
}

fn collect_proto_files(
    include_dirs: &[PathBuf],
    explicit_files: &[String],
    base_dir: Option<&Path>,
) -> Vec<PathBuf> {
    if !explicit_files.is_empty() {
        let mut out = Vec::new();
        for f in explicit_files {
            let direct = resolve_relative_path(base_dir, f);
            if direct.exists() {
                out.push(direct);
                continue;
            }
            for dir in include_dirs {
                let candidate = dir.join(f.trim());
                if candidate.exists() {
                    out.push(candidate);
                    break;
                }
            }
        }
        return out;
    }

    let mut discovered = Vec::new();
    for dir in include_dirs {
        walk_proto_files(dir, &mut discovered);
    }
    discovered.sort();
    discovered.dedup();
    discovered
}

fn walk_proto_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_proto_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("proto") {
            out.push(path);
        }
    }
}

fn compile_proto_pool(
    include_dirs: &[PathBuf],
    proto_files: &[PathBuf],
) -> Result<DescriptorPool, VelaError> {
    let mut includes: Vec<PathBuf> = include_dirs.to_vec();
    for file in proto_files {
        if let Some(parent) = file.parent()
            && !includes.iter().any(|d| d == parent)
        {
            includes.push(parent.to_path_buf());
        }
    }
    let mut compiler = protox::Compiler::new(includes).map_err(|e| {
        VelaError::Configuration(format!("Failed to initialize Protobuf compiler: {e}"))
    })?;
    compiler.include_source_info(false);
    compiler.include_imports(true);
    compiler.open_files(proto_files).map_err(|e| {
        VelaError::Configuration(format!("Failed to compile `.proto` sources: {e}"))
    })?;
    let bytes = compiler.encode_file_descriptor_set();
    DescriptorPool::decode(bytes.as_slice()).map_err(|e| {
        VelaError::Configuration(format!(
            "Failed to decode compiled Protobuf descriptors: {e}"
        ))
    })
}

/// Unwraps a 5-byte gRPC length-prefixed frame: `[compressed: u8][len: u32 BE][payload]`.
pub fn unwrap_grpc_frame(raw: &[u8]) -> Result<(Vec<u8>, bool, bool), VelaError> {
    if raw.len() < 5 {
        return Ok((raw.to_vec(), false, false));
    }
    let compressed = raw[0] != 0;
    let len = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]) as usize;
    if raw.len() < 5 + len {
        return Ok((raw.to_vec(), false, false));
    }
    let frame = &raw[5..5 + len];
    if compressed {
        let mut decoder = GzDecoder::new(frame);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|e| VelaError::Configuration(format!("Failed to gunzip gRPC frame: {e}")))?;
        Ok((out, true, true))
    } else {
        Ok((frame.to_vec(), true, false))
    }
}

pub fn wrap_grpc_frame(payload: &[u8], compress: bool) -> Result<Vec<u8>, VelaError> {
    let body = if compress {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(payload)
            .map_err(|e| VelaError::Io(e.to_string()))?;
        encoder.finish().map_err(|e| VelaError::Io(e.to_string()))?
    } else {
        payload.to_vec()
    };
    let len = u32::try_from(body.len())
        .map_err(|_| VelaError::Configuration("gRPC frame exceeds 4 GiB".into()))?;
    let mut out = Vec::with_capacity(5 + body.len());
    out.push(u8::from(compress));
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Schema-less Protobuf wire-format decoder returning field-number keyed JSON.
pub fn decode_raw_protobuf_wire(input: &[u8], depth: usize) -> Result<Value, VelaError> {
    if depth > 12 {
        return Err(VelaError::Configuration(
            "Protobuf wire nesting exceeded depth limit".into(),
        ));
    }
    let mut cursor = 0usize;
    let mut fields: Map<String, Value> = Map::new();

    while cursor < input.len() {
        let tag = read_varint(input, &mut cursor)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x7) as u8;
        if field_num == 0 {
            return Err(VelaError::Configuration(
                "Invalid protobuf field number 0".into(),
            ));
        }

        let val = match wire_type {
            0 => Value::from(read_varint(input, &mut cursor)?),
            1 => {
                if cursor + 8 > input.len() {
                    return Err(VelaError::Configuration(
                        "Truncated 64-bit protobuf field".into(),
                    ));
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&input[cursor..cursor + 8]);
                cursor += 8;
                Value::from(u64::from_le_bytes(arr))
            }
            2 => {
                let len = read_varint(input, &mut cursor)? as usize;
                if cursor + len > input.len() {
                    return Err(VelaError::Configuration(
                        "Truncated length-delimited protobuf field".into(),
                    ));
                }
                let slice = &input[cursor..cursor + len];
                cursor += len;
                decode_length_delimited(slice, depth + 1)
            }
            5 => {
                if cursor + 4 > input.len() {
                    return Err(VelaError::Configuration(
                        "Truncated 32-bit protobuf field".into(),
                    ));
                }
                let mut arr = [0u8; 4];
                arr.copy_from_slice(&input[cursor..cursor + 4]);
                cursor += 4;
                Value::from(u32::from_le_bytes(arr))
            }
            other => {
                return Err(VelaError::Configuration(format!(
                    "Unsupported protobuf wire type {other}"
                )));
            }
        };

        let key = field_num.to_string();
        match fields.get_mut(&key) {
            Some(Value::Array(arr)) => arr.push(val),
            Some(existing) => {
                let prev = std::mem::replace(existing, Value::Null);
                *existing = Value::Array(vec![prev, val]);
            }
            None => {
                fields.insert(key, val);
            }
        }
    }

    if fields.is_empty() && !input.is_empty() {
        return Err(VelaError::Configuration(
            "Empty protobuf wire decode".into(),
        ));
    }
    Ok(Value::Object(fields))
}

fn decode_length_delimited(slice: &[u8], depth: usize) -> Value {
    if slice.is_empty() {
        return Value::String(String::new());
    }
    if let Ok(text) = std::str::from_utf8(slice)
        && text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
    {
        return Value::String(text.to_owned());
    }
    if let Ok(nested) = decode_raw_protobuf_wire(slice, depth)
        && nested.as_object().is_some_and(|m| !m.is_empty())
    {
        return nested;
    }
    Value::String(format!(
        "base64:{}",
        base64::engine::general_purpose::STANDARD.encode(slice)
    ))
}

fn read_varint(input: &[u8], cursor: &mut usize) -> Result<u64, VelaError> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *cursor < input.len() && shift < 64 {
        let byte = input[*cursor];
        *cursor += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err(VelaError::Configuration("Malformed protobuf varint".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_domain::{CaptureHeader, ProtobufEndpointMapping, TrafficMatcher};

    const SAMPLE_PROTO: &str = r#"
syntax = "proto3";
package user.v1;

service UserService {
  rpc GetProfile (GetProfileRequest) returns (GetProfileResponse);
}

message GetProfileRequest {
  string user_id = 1;
  bool include_roles = 2;
}

message GetProfileResponse {
  string user_id = 1;
  string name = 2;
  bool is_vip = 3;
  int32 quota = 4;
}
"#;

    #[test]
    fn grpc_and_http_protobuf_decode_and_roundtrip_encode() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = tempfile::tempdir()?;
        let proto_path = dir.path().join("user.proto");
        std::fs::write(&proto_path, SAMPLE_PROTO)?;

        let plugin = ProtobufDecoderPlugin::new();
        let config = ProtobufConfig {
            include_dirs: vec![dir.path().to_string_lossy().into_owned()],
            files: Vec::new(),
            mappings: vec![ProtobufEndpointMapping {
                id: "http-profile".into(),
                matcher: TrafficMatcher {
                    url: Some("*/api/v1/profile".into()),
                    ..TrafficMatcher::default()
                },
                request_type: Some("user.v1.GetProfileRequest".into()),
                response_type: Some("user.v1.GetProfileResponse".into()),
            }],
        };
        let (files, msgs) = plugin.load_config(config, None)?;
        assert_eq!(files, 1);
        assert_eq!(msgs, 2);

        // Build a real protobuf payload via encode -> decode roundtrip on gRPC endpoint.
        let grpc_meta = PayloadMeta::from_response(
            "POST",
            "https://rpc.example.com/user.v1.UserService/GetProfile",
            "rpc.example.com",
            "/user.v1.UserService/GetProfile",
            &[CaptureHeader {
                name: "Content-Type".into(),
                value: "application/grpc".into(),
            }],
        );
        let initial = DecodedPayload {
            protocol: "gRPC".into(),
            message_type: Some("user.v1.GetProfileResponse".into()),
            grpc_framed: true,
            grpc_compressed: false,
            json: serde_json::json!({
                "userId": "u-42",
                "name": "Alice",
                "isVip": false,
                "quota": 100
            }),
            pretty_text: String::new(),
            schema_resolved: true,
            ..DecodedPayload::default()
        };
        let wire_grpc = plugin.encode(&grpc_meta, &initial)?;
        assert_eq!(
            plugin.detect(&grpc_meta, &wire_grpc),
            DecodeConfidence::High
        );

        let decoded = plugin.decode(&grpc_meta, &wire_grpc)?;
        assert!(decoded.schema_resolved);
        assert!(decoded.grpc_framed);
        assert_eq!(
            decoded.message_type.as_deref(),
            Some("user.v1.GetProfileResponse")
        );
        assert_eq!(decoded.json["name"], "Alice");
        assert_eq!(decoded.json["isVip"], false);

        // Also test HTTP+Protobuf explicit mapping without gRPC framing.
        let http_meta = PayloadMeta::from_response(
            "POST",
            "https://api.example.com/api/v1/profile",
            "api.example.com",
            "/api/v1/profile",
            &[CaptureHeader {
                name: "Content-Type".into(),
                value: "application/x-protobuf".into(),
            }],
        );
        let raw_pb = &wire_grpc[5..];
        let http_decoded = plugin.decode(&http_meta, raw_pb)?;
        assert!(http_decoded.schema_resolved);
        assert!(!http_decoded.grpc_framed);
        assert_eq!(http_decoded.json["quota"], 100);

        // Also test schema-less fallback when no .proto is loaded.
        let bare_plugin = ProtobufDecoderPlugin::new();
        let fallback = bare_plugin.decode(&http_meta, raw_pb)?;
        assert!(!fallback.schema_resolved);
        assert_eq!(fallback.json["1"], "u-42");
        assert_eq!(fallback.json["2"], "Alice");

        // Verify gRPC method discovery, sample JSON generation, and request/response frame codecs.
        let methods = plugin.list_grpc_methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].service, "user.v1.UserService");
        assert_eq!(methods[0].method, "GetProfile");
        assert_eq!(methods[0].full_path, "/user.v1.UserService/GetProfile");
        assert_eq!(methods[0].input_type, "user.v1.GetProfileRequest");
        assert_eq!(methods[0].output_type, "user.v1.GetProfileResponse");
        let sample: Value = serde_json::from_str(&methods[0].sample_request_json)?;
        assert!(sample.get("userId").is_some());
        assert!(sample.get("includeRoles").is_some());

        let req_frame = plugin.encode_grpc_request(
            "user.v1.UserService",
            "GetProfile",
            r#"{"userId":"u-99","includeRoles":true}"#,
        )?;
        assert!(req_frame.len() > 5);
        assert_eq!(req_frame[0], 0);
        let decoded_resp_text =
            plugin.decode_grpc_response("user.v1.UserService", "GetProfile", &wire_grpc)?;
        let decoded_resp: Value = serde_json::from_str(&decoded_resp_text)?;
        assert_eq!(decoded_resp["name"], "Alice");
        assert_eq!(decoded_resp["quota"], 100);
        Ok(())
    }
}
