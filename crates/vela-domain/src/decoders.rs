//! Pure, stateless built-in protocol decoders for SSE, JWT, and GraphQL.
//! Shared by `vela-plugin` (capture pipeline) and `vela-ui` (Capture Inspector tabs).

use crate::capture::{CapturedExchange, StreamKind};
use crate::toolbox::{JwtDecoded, decode_jwt, parse_query_params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

// ─────────────────────────────────────────────────────────────────────────────
// General-purpose Server-Sent Events (SSE) Decoder
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseEvent {
    pub index: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_json: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SseSummary {
    pub event_count: usize,
    pub event_types: Vec<String>,
    pub has_done_marker: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_transcript: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_usage: Option<String>,
}

/// Parses any standard `text/event-stream` payload into structured SSE events.
pub fn parse_sse_stream(raw: &str) -> Vec<SseEvent> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut events = Vec::new();

    let mut cur_id: Option<String> = None;
    let mut cur_event: Option<String> = None;
    let mut cur_retry: Option<u64> = None;
    let mut cur_data: Vec<String> = Vec::new();
    let mut has_fields = false;

    let flush = |events: &mut Vec<SseEvent>,
                 cur_id: &mut Option<String>,
                 cur_event: &mut Option<String>,
                 cur_retry: &mut Option<u64>,
                 cur_data: &mut Vec<String>,
                 has_fields: &mut bool| {
        if !*has_fields {
            return;
        }
        let data = cur_data.join("\n");
        let data_json = try_pretty_json(&data);
        let index = events.len() + 1;
        events.push(SseEvent {
            index,
            id: cur_id.take(),
            event: cur_event.take(),
            data,
            retry_ms: cur_retry.take(),
            data_json,
        });
        cur_data.clear();
        *has_fields = false;
    };

    for line in normalized.split('\n') {
        if line.is_empty() {
            flush(
                &mut events,
                &mut cur_id,
                &mut cur_event,
                &mut cur_retry,
                &mut cur_data,
                &mut has_fields,
            );
            continue;
        }
        if line.starts_with(':') {
            // Comment / keep-alive line
            continue;
        }
        let (field, raw_val) = match line.split_once(':') {
            Some((k, v)) => (k, v.strip_prefix(' ').unwrap_or(v)),
            None => (line, ""),
        };
        match field {
            "data" => {
                cur_data.push(raw_val.to_owned());
                has_fields = true;
            }
            "event" => {
                cur_event = Some(raw_val.to_owned());
                has_fields = true;
            }
            "id" => {
                if !raw_val.contains('\0') {
                    cur_id = Some(raw_val.to_owned());
                    has_fields = true;
                }
            }
            "retry" => {
                if let Ok(ms) = raw_val.trim().parse::<u64>() {
                    cur_retry = Some(ms);
                    has_fields = true;
                }
            }
            _ => {}
        }
    }

    flush(
        &mut events,
        &mut cur_id,
        &mut cur_event,
        &mut cur_retry,
        &mut cur_data,
        &mut has_fields,
    );

    events
}

/// Summarizes parsed SSE events, optionally aggregating OpenAI / Anthropic / Gemini AI deltas when present.
pub fn summarize_sse_events(events: &[SseEvent]) -> SseSummary {
    let mut event_types = Vec::new();
    let mut seen_types = HashSet::new();
    let mut has_done_marker = false;
    let mut ai_provider: Option<String> = None;
    let mut ai_model: Option<String> = None;
    let mut ai_chunks = Vec::new();
    let mut ai_usage: Option<String> = None;

    for ev in events {
        let ty = ev
            .event
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("message");
        if seen_types.insert(ty.to_owned()) {
            event_types.push(ty.to_owned());
        }
        let trimmed = ev.data.trim();
        if trimmed == "[DONE]" {
            has_done_marker = true;
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            if ai_model.is_none() {
                ai_model = val
                    .get("model")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        val.get("message")
                            .and_then(|m| m.get("model"))
                            .and_then(Value::as_str)
                    })
                    .or_else(|| val.get("modelVersion").and_then(Value::as_str))
                    .map(str::to_owned);
            }

            // OpenAI chat completions / responses delta
            if let Some(choices) = val.get("choices").and_then(Value::as_array) {
                if ai_provider.is_none() {
                    ai_provider = Some("OpenAI".into());
                }
                for choice in choices {
                    if let Some(text) = choice
                        .get("delta")
                        .and_then(|d| d.get("content"))
                        .and_then(Value::as_str)
                    {
                        ai_chunks.push(text.to_owned());
                    } else if let Some(text) = choice.get("text").and_then(Value::as_str) {
                        ai_chunks.push(text.to_owned());
                    }
                }
            }

            // Anthropic messages streaming delta
            if let Some(delta) = val.get("delta") {
                if let Some(text) = delta.get("text").and_then(Value::as_str) {
                    if ai_provider.is_none() {
                        ai_provider = Some("Anthropic".into());
                    }
                    ai_chunks.push(text.to_owned());
                } else if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                    if ai_provider.is_none() {
                        ai_provider = Some("Anthropic".into());
                    }
                    ai_chunks.push(text.to_owned());
                }
            }

            // Gemini generateContent streaming candidates
            if let Some(candidates) = val.get("candidates").and_then(Value::as_array) {
                if ai_provider.is_none() {
                    ai_provider = Some("Gemini".into());
                }
                for cand in candidates {
                    if let Some(parts) = cand
                        .get("content")
                        .and_then(|c| c.get("parts"))
                        .and_then(Value::as_array)
                    {
                        for part in parts {
                            if let Some(text) = part.get("text").and_then(Value::as_str) {
                                ai_chunks.push(text.to_owned());
                            }
                        }
                    }
                }
            }

            // Optional usage metadata
            if let Some(usage) = val
                .get("usage")
                .or_else(|| val.get("usageMetadata"))
                .filter(|u| !u.is_null())
            {
                ai_usage = Some(serde_json::to_string(usage).unwrap_or_default());
            }
        }
    }

    let ai_transcript = if ai_chunks.is_empty() {
        None
    } else {
        Some(ai_chunks.concat())
    };

    SseSummary {
        event_count: events.len(),
        event_types,
        has_done_marker,
        ai_provider,
        ai_model,
        ai_transcript,
        ai_usage,
    }
}

/// Parses SSE events from a `CapturedExchange` (supporting both raw `response_body` and `frames`).
pub fn parse_sse_exchange(ex: &CapturedExchange) -> Option<(Vec<SseEvent>, SseSummary)> {
    let has_sse_ct = ex.response_headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("content-type")
            && h.value.to_ascii_lowercase().contains("text/event-stream")
    });
    let looks_sse = ex.stream_kind == StreamKind::Sse
        || has_sse_ct
        || ex.response_body.starts_with("data:")
        || ex.response_body.starts_with("event:")
        || ex.response_body.contains("\ndata:");
    if !looks_sse {
        return None;
    }

    let mut events = parse_sse_stream(&ex.response_body);
    if events.is_empty() && !ex.frames.is_empty() {
        events = ex
            .frames
            .iter()
            .enumerate()
            .map(|(i, frame)| SseEvent {
                index: i + 1,
                id: None,
                event: frame.event_type.clone(),
                data: frame.payload.clone(),
                retry_ms: None,
                data_json: try_pretty_json(&frame.payload),
            })
            .collect();
    }
    if events.is_empty() {
        return None;
    }
    let summary = summarize_sse_events(&events);
    Some((events, summary))
}

fn try_pretty_json(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

// ─────────────────────────────────────────────────────────────────────────────
// JWT Inspector
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwtFinding {
    pub source: String,
    pub decoded: JwtDecoded,
}

/// Extracts and decodes all valid JWTs from headers, cookies, query parameters, and JSON/text bodies.
pub fn extract_jwts_from_exchange(ex: &CapturedExchange) -> Vec<JwtFinding> {
    let mut findings = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    // 1. Request headers & cookies
    for header in &ex.request_headers {
        scan_header_for_jwts(
            "Request",
            &header.name,
            &header.value,
            &mut findings,
            &mut seen,
        );
    }
    // 2. Query parameters
    for param in parse_query_params(&ex.url) {
        scan_text_for_jwts(
            &format!("Query Param: {}", param.key),
            &param.value,
            &mut findings,
            &mut seen,
        );
    }
    // 3. Request body (JSON fields or raw text)
    scan_body_for_jwts("Request", &ex.request_body, &mut findings, &mut seen);
    // 4. Response headers & Set-Cookie
    for header in &ex.response_headers {
        scan_header_for_jwts(
            "Response",
            &header.name,
            &header.value,
            &mut findings,
            &mut seen,
        );
    }
    // 5. Response body (JSON fields or raw text)
    scan_body_for_jwts("Response", &ex.response_body, &mut findings, &mut seen);

    findings
}

/// Extracts all valid JWTs from an arbitrary raw payload string (e.g. from `decode_payload`).
pub fn extract_jwts_from_text(source: &str, raw: &str) -> Vec<JwtFinding> {
    let mut findings = Vec::new();
    let mut seen = HashSet::new();
    scan_body_for_jwts(source, raw, &mut findings, &mut seen);
    findings
}

fn scan_header_for_jwts(
    side: &str,
    name: &str,
    value: &str,
    out: &mut Vec<JwtFinding>,
    seen: &mut HashSet<(String, String)>,
) {
    if name.eq_ignore_ascii_case("cookie") || name.eq_ignore_ascii_case("set-cookie") {
        for part in value.split(';') {
            let trimmed = part.trim();
            if let Some((ck, cv)) = trimmed.split_once('=') {
                scan_text_for_jwts(
                    &format!("{side} Cookie: {}", ck.trim()),
                    cv.trim(),
                    out,
                    seen,
                );
            }
        }
    } else {
        scan_text_for_jwts(&format!("{side} Header: {name}"), value, out, seen);
    }
}

fn scan_body_for_jwts(
    side: &str,
    body: &str,
    out: &mut Vec<JwtFinding>,
    seen: &mut HashSet<(String, String)>,
) {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return;
    }
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        scan_json_value_for_jwts(side, "", &val, out, seen);
        return;
    }
    scan_text_for_jwts(&format!("{side} Body"), trimmed, out, seen);
}

fn scan_json_value_for_jwts(
    side: &str,
    path: &str,
    val: &Value,
    out: &mut Vec<JwtFinding>,
    seen: &mut HashSet<(String, String)>,
) {
    match val {
        Value::String(s) => {
            let label = if path.is_empty() {
                format!("{side} JSON")
            } else {
                format!("{side} JSON: {path}")
            };
            scan_text_for_jwts(&label, s, out, seen);
        }
        Value::Object(map) => {
            for (k, v) in map {
                let child = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                scan_json_value_for_jwts(side, &child, v, out, seen);
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let child = format!("{path}[{idx}]");
                scan_json_value_for_jwts(side, &child, item, out, seen);
            }
        }
        _ => {}
    }
}

fn scan_text_for_jwts(
    source: &str,
    text: &str,
    out: &mut Vec<JwtFinding>,
    seen: &mut HashSet<(String, String)>,
) {
    for candidate in find_jwt_candidates(text) {
        if let Ok(decoded) = decode_jwt(candidate) {
            let key = (source.to_owned(), decoded.raw_token.clone());
            if seen.insert(key) {
                out.push(JwtFinding {
                    source: source.to_owned(),
                    decoded,
                });
            }
        }
    }
}

fn find_jwt_candidates(text: &str) -> Vec<&str> {
    let mut results = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Fast pre-check: JWT headers start with base64url("{\"...") => "eyJ"
        if i + 10 < bytes.len() && &bytes[i..i + 3] == b"eyJ" {
            let mut end = i;
            let mut dots = 0usize;
            while end < bytes.len() {
                let b = bytes[end];
                if b == b'.' {
                    dots += 1;
                    if dots > 2 {
                        break;
                    }
                    end += 1;
                } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=') {
                    end += 1;
                } else {
                    break;
                }
            }
            if dots == 2 {
                results.push(&text[i..end]);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    results
}

// ─────────────────────────────────────────────────────────────────────────────
// GraphQL Inspector
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphQlParsed {
    pub operation_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_name: Option<String>,
    pub fields: Vec<String>,
    pub formatted_query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables_json: Option<String>,
}

/// Parses a GraphQL JSON envelope or raw GraphQL document payload.
pub fn parse_graphql_payload(raw: &str, path: &str) -> Option<GraphQlParsed> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let path_hint = path.to_ascii_lowercase().contains("graphql");

    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let val: Value = serde_json::from_str(trimmed).ok()?;
        let obj = match &val {
            Value::Object(map) => map,
            Value::Array(items) => items.first()?.as_object()?,
            _ => return None,
        };
        let query = obj
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|q| !q.is_empty())?;
        let explicit_op_name = obj
            .get("operationName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let variables_json = obj
            .get("variables")
            .filter(|v| !v.is_null())
            .and_then(|v| serde_json::to_string_pretty(v).ok());

        return Some(parse_graphql_document(
            query,
            explicit_op_name,
            variables_json,
        ));
    }

    // Raw `application/graphql` document
    if path_hint
        || trimmed.starts_with("query ")
        || trimmed.starts_with("mutation ")
        || trimmed.starts_with("subscription ")
    {
        return Some(parse_graphql_document(trimmed, None, None));
    }

    None
}

/// Parses GraphQL request details from a `CapturedExchange` (POST JSON, raw GraphQL, or GET query params).
pub fn parse_graphql_exchange(ex: &CapturedExchange) -> Option<GraphQlParsed> {
    let ct_graphql = ex.request_headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("content-type")
            && h.value.to_ascii_lowercase().contains("application/graphql")
    });
    if ct_graphql && !ex.request_body.trim().is_empty() {
        return Some(parse_graphql_document(ex.request_body.trim(), None, None));
    }
    if let Some(parsed) = parse_graphql_payload(&ex.request_body, &ex.path) {
        return Some(parsed);
    }

    // GET /graphql?query=...&operationName=...&variables=...
    if ex.method.eq_ignore_ascii_case("GET") && ex.path.to_ascii_lowercase().contains("graphql") {
        let params = parse_query_params(&ex.url);
        let query = params
            .iter()
            .find(|p| p.key == "query")
            .map(|p| p.value.trim())
            .filter(|q| !q.is_empty())?;
        let op_name = params
            .iter()
            .find(|p| p.key == "operationName")
            .map(|p| p.value.trim().to_owned())
            .filter(|s| !s.is_empty());
        let variables_json = params
            .iter()
            .find(|p| p.key == "variables")
            .and_then(|p| serde_json::from_str::<Value>(&p.value).ok())
            .and_then(|v| serde_json::to_string_pretty(&v).ok());
        return Some(parse_graphql_document(query, op_name, variables_json));
    }

    None
}

fn parse_graphql_document(
    query: &str,
    explicit_op_name: Option<String>,
    variables_json: Option<String>,
) -> GraphQlParsed {
    let cleaned = strip_graphql_comments(query);
    let trimmed = cleaned.trim_start();

    let (operation_type, parsed_op_name) = extract_operation_header(trimmed);
    let operation_name = explicit_op_name.or(parsed_op_name);
    let fields = extract_top_level_fields(trimmed);
    let formatted_query = format_graphql_query(query);

    GraphQlParsed {
        operation_type,
        operation_name,
        fields,
        formatted_query,
        variables_json,
    }
}

fn strip_graphql_comments(query: &str) -> String {
    query
        .lines()
        .map(|line| {
            let mut in_str = false;
            let mut escaped = false;
            for (idx, ch) in line.char_indices() {
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if ch == '\\' {
                        escaped = true;
                    } else if ch == '"' {
                        in_str = false;
                    }
                } else if ch == '"' {
                    in_str = true;
                } else if ch == '#' {
                    return &line[..idx];
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn extract_operation_header(trimmed: &str) -> (String, Option<String>) {
    for kw in ["query", "mutation", "subscription"] {
        if let Some(rest) = trimmed.strip_prefix(kw)
            && rest
                .chars()
                .next()
                .is_some_and(|c| c.is_whitespace() || c == '(' || c == '{')
        {
            let after_ws = rest.trim_start();
            let name: String = after_ws
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let op_name = if name.is_empty() { None } else { Some(name) };
            return (kw.to_owned(), op_name);
        }
    }
    ("query".to_owned(), None)
}

fn extract_top_level_fields(cleaned: &str) -> Vec<String> {
    let Some(open_idx) = cleaned.find('{') else {
        return Vec::new();
    };
    let bytes = cleaned.as_bytes();
    let mut i = open_idx + 1;
    let mut brace_depth = 1usize;
    let mut paren_depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut fields = Vec::new();

    while i < bytes.len() && brace_depth > 0 {
        let ch = bytes[i] as char;
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                i += 1;
            }
            '{' => {
                brace_depth += 1;
                i += 1;
            }
            '}' => {
                brace_depth = brace_depth.saturating_sub(1);
                i += 1;
            }
            '(' => {
                paren_depth += 1;
                i += 1;
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                i += 1;
            }
            '@' if brace_depth == 1 && paren_depth == 0 => {
                // Skip directive name
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
            }
            '.' if brace_depth == 1 && paren_depth == 0 => {
                // Skip fragment spread (`...Frag` or `... on Type`)
                while i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if &cleaned[start..i] == "on" {
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                }
            }
            c if brace_depth == 1 && paren_depth == 0 && (c.is_ascii_alphabetic() || c == '_') => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let ident = &cleaned[start..i];
                // Check if this identifier is an alias (`alias: realField`)
                let mut look = i;
                while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                if look < bytes.len() && bytes[look] == b':' {
                    look += 1;
                    while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                        look += 1;
                    }
                    let real_start = look;
                    while look < bytes.len()
                        && (bytes[look].is_ascii_alphanumeric() || bytes[look] == b'_')
                    {
                        look += 1;
                    }
                    if look > real_start {
                        let real_field = &cleaned[real_start..look];
                        if !fields.iter().any(|f| f == real_field) {
                            fields.push(real_field.to_owned());
                        }
                        i = look;
                        continue;
                    }
                }
                if !fields.iter().any(|f| f == ident) {
                    fields.push(ident.to_owned());
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    fields
}

fn format_graphql_query(query: &str) -> String {
    let trimmed = query.trim();
    if trimmed.contains('\n') {
        // Re-indent existing multiline query cleanly
        let mut out = Vec::new();
        let mut indent = 0usize;
        for line in trimmed.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            if l.starts_with('}') {
                indent = indent.saturating_sub(1);
            }
            out.push(format!("{}{}", "  ".repeat(indent), l));
            let opens = l.chars().filter(|&c| c == '{').count();
            let closes = l.chars().filter(|&c| c == '}').count();
            if opens > closes {
                indent += opens - closes;
            } else if closes > opens && !l.starts_with('}') {
                indent = indent.saturating_sub(closes - opens);
            }
        }
        return out.join("\n");
    }

    // Format compact single-line query into indented lines
    let mut out = String::new();
    let mut indent = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut paren_depth = 0usize;

    for ch in trimmed.chars() {
        if in_str {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                out.push(ch);
            }
            '(' => {
                paren_depth += 1;
                out.push(ch);
            }
            ')' => {
                paren_depth = paren_depth.saturating_sub(1);
                out.push(ch);
            }
            '{' if paren_depth == 0 => {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
                out.push_str("{\n");
                indent += 1;
                out.push_str(&"  ".repeat(indent));
            }
            '}' if paren_depth == 0 => {
                indent = indent.saturating_sub(1);
                while out.ends_with(' ') {
                    out.pop();
                }
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str(&"  ".repeat(indent));
                out.push('}');
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::CaptureHeader;
    use crate::toolbox::{JwtAlgorithm, encode_jwt};

    #[test]
    fn parses_general_non_llm_sse_stream() {
        let raw = ": keep-alive\nid: 101\nevent: price.tick\nretry: 3000\ndata: {\"symbol\":\"BTC\",\"price\":94250}\n\nid: 102\nevent: alert\ndata: line one\ndata: line two\n\n";
        let events = parse_sse_stream(raw);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id.as_deref(), Some("101"));
        assert_eq!(events[0].event.as_deref(), Some("price.tick"));
        assert_eq!(events[0].retry_ms, Some(3000));
        assert!(events[0].data_json.is_some());
        assert_eq!(events[1].data, "line one\nline two");
        assert!(events[1].data_json.is_none());

        let summary = summarize_sse_events(&events);
        assert_eq!(summary.event_count, 2);
        assert_eq!(summary.event_types, vec!["price.tick", "alert"]);
        assert!(summary.ai_transcript.is_none());
    }

    #[test]
    fn summarizes_ai_sse_stream_transcript() {
        let raw = "data: {\"model\":\"gpt-4o\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\ndata: {\"model\":\"gpt-4o\",\"choices\":[{\"delta\":{\"content\":\"Vela!\"}}]}\n\ndata: [DONE]\n\n";
        let events = parse_sse_stream(raw);
        let summary = summarize_sse_events(&events);
        assert_eq!(summary.event_count, 3);
        assert!(summary.has_done_marker);
        assert_eq!(summary.ai_provider.as_deref(), Some("OpenAI"));
        assert_eq!(summary.ai_model.as_deref(), Some("gpt-4o"));
        assert_eq!(summary.ai_transcript.as_deref(), Some("Hello Vela!"));
    }

    #[test]
    fn extracts_jwts_from_headers_cookies_and_json_bodies() {
        let tok1 = encode_jwt(
            r#"{"alg":"HS256","typ":"JWT"}"#,
            r#"{"sub":"u_1","role":"admin","exp":1900000000}"#,
            "secret-1",
            JwtAlgorithm::Hs256,
        )
        .unwrap_or_default();
        let tok2 = encode_jwt(
            r#"{"alg":"HS256","typ":"JWT"}"#,
            r#"{"sub":"u_2","scope":"refresh","exp":1900000000}"#,
            "secret-2",
            JwtAlgorithm::Hs256,
        )
        .unwrap_or_default();

        let ex = CapturedExchange {
            url: "https://api.example.com/v1/session".into(),
            request_headers: vec![
                CaptureHeader {
                    name: "Authorization".into(),
                    value: format!("Bearer {tok1}"),
                },
                CaptureHeader {
                    name: "Cookie".into(),
                    value: format!("session_jwt={tok2}; theme=dark"),
                },
            ],
            response_body: format!(r#"{{"auth":{{"access_token":"{tok1}"}}}}"#),
            ..CapturedExchange::default()
        };

        let findings = extract_jwts_from_exchange(&ex);
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].source, "Request Header: Authorization");
        assert_eq!(findings[1].source, "Request Cookie: session_jwt");
        assert_eq!(findings[2].source, "Response JSON: auth.access_token");
    }

    #[test]
    fn parses_graphql_mutation_and_fields() {
        let ex = CapturedExchange {
            method: "POST".into(),
            path: "/graphql".into(),
            request_body: r#"{"operationName":"UpdateProfile","query":"mutation UpdateProfile($id: ID!) { profile: updateUser(id: $id) { id name } auditLog { ok } }","variables":{"id":"u_42"}}"#.into(),
            ..CapturedExchange::default()
        };
        let parsed = parse_graphql_exchange(&ex).unwrap_or_default();
        assert_eq!(parsed.operation_type, "mutation");
        assert_eq!(parsed.operation_name.as_deref(), Some("UpdateProfile"));
        assert_eq!(parsed.fields, vec!["updateUser", "auditLog"]);
        assert!(
            parsed
                .variables_json
                .as_deref()
                .unwrap_or("")
                .contains("u_42")
        );
        assert!(parsed.formatted_query.contains("mutation UpdateProfile"));
    }
}
