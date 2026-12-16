use std::cmp::Ordering;
use vela_domain::{CaptureAction, CaptureHeader, CapturedExchange, StreamKind, glob_match};

/// Sortable columns in the Capture table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureSortColumn {
    #[default]
    Default,
    Status,
    Size,
    Duration,
    Url,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortDirection {
    #[default]
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureSort {
    pub column: CaptureSortColumn,
    pub direction: SortDirection,
}

impl CaptureSort {
    pub fn toggle(&mut self, col: CaptureSortColumn) {
        if self.column != col {
            self.column = col;
            self.direction = SortDirection::Asc;
        } else if self.direction == SortDirection::Asc {
            self.direction = SortDirection::Desc;
        } else {
            self.column = CaptureSortColumn::Default;
            self.direction = SortDirection::Asc;
        }
    }

    pub fn indicator(self, col: CaptureSortColumn) -> &'static str {
        if self.column != col {
            return "";
        }
        match self.direction {
            SortDirection::Asc => " ↑",
            SortDirection::Desc => " ↓",
        }
    }
}

/// Sorts filtered Capture rows in-place when a column sort is active.
pub fn sort_exchanges(list: &mut [&CapturedExchange], sort: CaptureSort) {
    if sort.column == CaptureSortColumn::Default {
        return;
    }
    list.sort_by(|a, b| {
        let ord = match sort.column {
            CaptureSortColumn::Default => Ordering::Equal,
            CaptureSortColumn::Status => a
                .status
                .unwrap_or(0)
                .cmp(&b.status.unwrap_or(0))
                .then_with(|| a.id.cmp(&b.id)),
            CaptureSortColumn::Size => a
                .response_bytes
                .cmp(&b.response_bytes)
                .then_with(|| a.id.cmp(&b.id)),
            CaptureSortColumn::Duration => a
                .elapsed_ms
                .cmp(&b.elapsed_ms)
                .then_with(|| a.id.cmp(&b.id)),
            CaptureSortColumn::Url => {
                let a_url = format!("{}{}", a.host, a.path).to_ascii_lowercase();
                let b_url = format!("{}{}", b.host, b.path).to_ascii_lowercase();
                a_url.cmp(&b_url).then_with(|| a.id.cmp(&b.id))
            }
        };
        match sort.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        }
    });
}

/// Parsed gRPC status and optional message extracted from response headers/trailers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrpcStatusInfo {
    pub code: u16,
    pub name: &'static str,
    pub message: Option<String>,
}

impl GrpcStatusInfo {
    pub fn is_ok(&self) -> bool {
        self.code == 0
    }
}

/// Aggregated LLM tool call parsed from SSE delta chunks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LlmToolCall {
    pub id: Option<String>,
    pub name: String,
    pub arguments: String,
}

/// Token usage summary parsed from SSE chunks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LlmUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
}

impl LlmUsage {
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none() && self.output_tokens.is_none() && self.total_tokens.is_none()
    }
}

/// Aggregated LLM streaming transcript parsed purely from SSE `data:` JSON frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmTranscript {
    pub provider: &'static str,
    pub model: Option<String>,
    pub thinking_text: String,
    pub assistant_text: String,
    pub tool_calls: Vec<LlmToolCall>,
    pub usage: Option<LlmUsage>,
    pub finish_reason: Option<String>,
    pub chunk_count: usize,
}

/// Returns true when the exchange is an SSE (`text/event-stream`) stream.
pub fn is_sse_exchange(ex: &CapturedExchange) -> bool {
    ex.stream_kind == StreamKind::Sse
        || ex.response_headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("content-type")
                && h.value.to_ascii_lowercase().contains("text/event-stream")
        })
}

/// Returns true when the exchange contains at least one decodable JWT.
pub fn exchange_has_jwt(ex: &CapturedExchange) -> bool {
    !vela_domain::extract_jwts_from_exchange(ex).is_empty()
}

/// Returns the display badge for a custom external plugin that decoded this exchange.
pub fn external_plugin_badge(ex: &CapturedExchange) -> Option<String> {
    if !ex.is_decoded_by_external_plugin() {
        return None;
    }
    let name = ex
        .decoded_by
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or(ex.decoded_by_id.as_deref().filter(|s| !s.trim().is_empty()))
        .unwrap_or("Custom");
    Some(format!("Plugin · {name}"))
}

/// Steps keyboard selection up/down across filtered exchange IDs.
pub fn step_selection(ids: &[u64], current: Option<u64>, delta: isize) -> Option<(usize, u64)> {
    if ids.is_empty() {
        return None;
    }
    let idx = match current.and_then(|id| ids.iter().position(|&item| item == id)) {
        Some(pos) => {
            if delta < 0 {
                pos.saturating_sub(delta.unsigned_abs())
            } else {
                pos.saturating_add(delta as usize).min(ids.len() - 1)
            }
        }
        None => {
            if delta < 0 {
                ids.len() - 1
            } else {
                0
            }
        }
    };
    Some((idx, ids[idx]))
}

/// Produces a single-line preview of a stream frame payload.
pub fn frame_payload_preview(payload: &str, max_chars: usize) -> String {
    let mut compact = String::new();
    let mut prev_space = false;
    for ch in payload.trim().chars() {
        if ch.is_whitespace() {
            if !prev_space {
                compact.push(' ');
                prev_space = true;
            }
        } else {
            compact.push(ch);
            prev_space = false;
        }
    }
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let mut out: String = compact.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Extracts `grpc-status` and optional percent-decoded `grpc-message` from header slices.
pub fn extract_grpc_status(header_slices: &[&[CaptureHeader]]) -> Option<GrpcStatusInfo> {
    let mut status_val: Option<&str> = None;
    let mut message_val: Option<&str> = None;
    for headers in header_slices {
        for h in *headers {
            if h.name.eq_ignore_ascii_case("grpc-status") {
                status_val = Some(h.value.trim());
            } else if h.name.eq_ignore_ascii_case("grpc-message") {
                let trimmed = h.value.trim();
                if !trimmed.is_empty() {
                    message_val = Some(trimmed);
                }
            }
        }
    }
    let code = status_val?.parse::<u16>().ok()?;
    Some(GrpcStatusInfo {
        code,
        name: grpc_status_name(code),
        message: message_val.map(percent_decode),
    })
}

fn grpc_status_name(code: u16) -> &'static str {
    match code {
        0 => "OK",
        1 => "CANCELLED",
        2 => "UNKNOWN",
        3 => "INVALID_ARGUMENT",
        4 => "DEADLINE_EXCEEDED",
        5 => "NOT_FOUND",
        6 => "ALREADY_EXISTS",
        7 => "PERMISSION_DENIED",
        8 => "RESOURCE_EXHAUSTED",
        9 => "FAILED_PRECONDITION",
        10 => "ABORTED",
        11 => "OUT_OF_RANGE",
        12 => "UNIMPLEMENTED",
        13 => "INTERNAL",
        14 => "UNAVAILABLE",
        15 => "DATA_LOSS",
        16 => "UNAUTHENTICATED",
        _ => "CODE",
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Evaluates Capture filter bar queries supporting Structured Filter DSL
/// (`status:5xx`, `status:>=400`, `status:200`, `method:POST`, `host:*.openai.com`,
/// `protocol:grpc`, `duration:>500ms`, `has:rewrite`, `has:mock`, negation `!host:...` /
/// `!status:200`), free-text, regex mode, and optional full-body search across
/// `request_body`, `response_body`, `decoded_request_body`, and `decoded_response_body`.
pub fn matches_capture_search(
    ex: &CapturedExchange,
    raw_query: &str,
    regex_mode: bool,
    body_search: bool,
) -> Result<bool, String> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return Ok(true);
    }

    let tokens = split_search_tokens(trimmed);
    for raw_token in &tokens {
        let (negated, token) = if let Some(rest) = raw_token.strip_prefix('!')
            && !rest.is_empty()
        {
            (true, rest)
        } else {
            (false, raw_token.as_str())
        };

        let matched = eval_search_token(ex, token, regex_mode, body_search)?;
        if negated {
            if matched {
                return Ok(false);
            }
        } else if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}

fn eval_search_token(
    ex: &CapturedExchange,
    token: &str,
    regex_mode: bool,
    body_search: bool,
) -> Result<bool, String> {
    if let Some((key, val)) = token.split_once(':')
        && !val.is_empty()
    {
        let key_lower = key.to_ascii_lowercase();
        match key_lower.as_str() {
            "status" | "s" => return eval_status_filter(ex.status, val),
            "method" | "m" => {
                return Ok(val
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .any(|m| ex.method.eq_ignore_ascii_case(m)));
            }
            "host" | "h" => return eval_text_field(&ex.host, val, regex_mode),
            "path" | "p" => return eval_text_field(&ex.path, val, regex_mode),
            "url" | "u" => return eval_text_field(&ex.url, val, regex_mode),
            "protocol" | "proto" => return Ok(eval_protocol_filter(ex, val)),
            "duration" | "time" | "elapsed" => return eval_duration_filter(ex.elapsed_ms, val),
            "has" => return eval_has_filter(ex, val),
            "process" | "app" | "src" => {
                let proc_name = ex.client_process.as_deref().unwrap_or("");
                return eval_text_field(proc_name, val, regex_mode);
            }
            "ip" | "client" => return eval_text_field(&ex.client_ip, val, regex_mode),
            "body" | "b" => {
                return eval_body_token(ex, val, regex_mode);
            }
            "json" | "jq" => {
                return vela_runtime::matches_capture_filter(ex, token, regex_mode)
                    .map_err(|err| err.to_string());
            }
            _ if key_lower.starts_with("header.") => {
                let name = key_lower.trim_start_matches("header.");
                if !name.is_empty() {
                    let all_headers = ex
                        .request_headers
                        .iter()
                        .chain(ex.response_headers.iter())
                        .chain(ex.response_trailers.iter());
                    for h in all_headers {
                        if h.name.eq_ignore_ascii_case(name)
                            && eval_text_field(&h.value, val, regex_mode)?
                        {
                            return Ok(true);
                        }
                    }
                    return Ok(false);
                }
            }
            _ if key_lower.starts_with("query.") => {
                let name = key.split_once('.').map(|(_, r)| r).unwrap_or("");
                if !name.is_empty() {
                    let Some((_, query)) = ex.url.split_once('?') else {
                        return Ok(false);
                    };
                    let query = query.split('#').next().unwrap_or(query);
                    for part in query.split('&').filter(|p| !p.is_empty()) {
                        let (k, v) = part.split_once('=').unwrap_or((part, ""));
                        if k == name && eval_text_field(v, val, regex_mode)? {
                            return Ok(true);
                        }
                    }
                    return Ok(false);
                }
            }
            _ => {}
        }
    }

    let is_regex_token = regex_mode
        || (token.len() >= 2 && token.starts_with('/') && token.ends_with('/'))
        || token.starts_with("regex:");

    if !is_regex_token {
        return Ok(matches_plain_term(ex, token, body_search));
    }

    if body_search {
        let primary = vela_runtime::matches_capture_filter(ex, token, regex_mode)
            .map_err(|err| err.to_string())?;
        if primary {
            return Ok(true);
        }
        if let Some(decoded_req) = ex.decoded_request_body.as_deref()
            && ex.decoded_response_body.is_some()
        {
            let mut alt = metadata_copy(ex);
            alt.response_body = decoded_req.to_owned();
            if vela_runtime::matches_capture_filter(&alt, token, regex_mode)
                .map_err(|err| err.to_string())?
            {
                return Ok(true);
            }
        }
        Ok(false)
    } else {
        let meta = metadata_copy(ex);
        vela_runtime::matches_capture_filter(&meta, token, regex_mode)
            .map_err(|err| err.to_string())
    }
}

fn eval_text_field(haystack: &str, pattern: &str, regex_mode: bool) -> Result<bool, String> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Ok(true);
    }
    let is_regex = regex_mode
        || (trimmed.len() >= 2 && trimmed.starts_with('/') && trimmed.ends_with('/'))
        || trimmed.starts_with("regex:");
    if is_regex {
        let probe = CapturedExchange {
            url: haystack.to_owned(),
            ..CapturedExchange::default()
        };
        let query = format!("url:{trimmed}");
        return vela_runtime::matches_capture_filter(&probe, &query, regex_mode)
            .map_err(|err| err.to_string());
    }
    if trimmed.contains('*') {
        Ok(glob_match(trimmed, haystack))
    } else {
        Ok(haystack
            .to_ascii_lowercase()
            .contains(&trimmed.to_ascii_lowercase()))
    }
}

fn eval_body_token(ex: &CapturedExchange, pattern: &str, regex_mode: bool) -> Result<bool, String> {
    let trimmed = pattern.trim();
    let is_regex = regex_mode
        || (trimmed.len() >= 2 && trimmed.starts_with('/') && trimmed.ends_with('/'))
        || trimmed.starts_with("regex:");
    if is_regex {
        let query = format!("body:{trimmed}");
        if vela_runtime::matches_capture_filter(ex, &query, regex_mode)
            .map_err(|err| err.to_string())?
        {
            return Ok(true);
        }
        if let Some(decoded_req) = ex.decoded_request_body.as_deref() {
            let mut alt = metadata_copy(ex);
            alt.response_body = decoded_req.to_owned();
            if vela_runtime::matches_capture_filter(&alt, &query, regex_mode)
                .map_err(|err| err.to_string())?
            {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let needle = trimmed.to_ascii_lowercase();
    let has = |hay: &str| {
        if trimmed.contains('*') {
            glob_match(trimmed, hay)
        } else {
            hay.to_ascii_lowercase().contains(&needle)
        }
    };
    Ok(has(&ex.request_body)
        || has(&ex.response_body)
        || ex.decoded_request_body.as_deref().is_some_and(has)
        || ex.decoded_response_body.as_deref().is_some_and(has)
        || ex.frames.iter().any(|f| has(&f.payload)))
}

fn eval_status_filter(status: Option<u16>, expr: &str) -> Result<bool, String> {
    let expr = expr.trim();
    if expr.is_empty() {
        return Ok(true);
    }
    for part in expr.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if eval_single_status_expr(status, part)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn eval_single_status_expr(status: Option<u16>, part: &str) -> Result<bool, String> {
    if let Some(rest) = part.strip_prefix(">=") {
        let n = rest
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status filter `{part}`"))?;
        return Ok(status.is_some_and(|code| code >= n));
    }
    if let Some(rest) = part.strip_prefix("<=") {
        let n = rest
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status filter `{part}`"))?;
        return Ok(status.is_some_and(|code| code <= n));
    }
    if let Some(rest) = part.strip_prefix('>') {
        let n = rest
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status filter `{part}`"))?;
        return Ok(status.is_some_and(|code| code > n));
    }
    if let Some(rest) = part.strip_prefix('<') {
        let n = rest
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status filter `{part}`"))?;
        return Ok(status.is_some_and(|code| code < n));
    }
    let lower = part.to_ascii_lowercase();
    if lower.len() == 3 && lower.ends_with("xx") {
        let first = lower
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .ok_or_else(|| format!("Invalid status class `{part}`"))? as u16;
        return Ok(status.is_some_and(|code| code / 100 == first));
    }
    if let Some((start, end)) = lower.split_once('-') {
        let s = start
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status range `{part}`"))?;
        let e = end
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("Invalid status range `{part}`"))?;
        return Ok(status.is_some_and(|code| code >= s && code <= e));
    }
    let exact = lower
        .parse::<u16>()
        .map_err(|_| format!("Invalid status filter `{part}`"))?;
    Ok(status == Some(exact))
}

fn eval_protocol_filter(ex: &CapturedExchange, val: &str) -> bool {
    for part in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let p = part.to_ascii_lowercase();
        let matched = match p.as_str() {
            "grpc" => {
                ex.protocol_tag
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("grpc"))
                    || extract_grpc_status(&[&ex.response_headers, &ex.response_trailers]).is_some()
                    || ex.request_headers.iter().any(|h| {
                        h.name.eq_ignore_ascii_case("content-type")
                            && h.value.to_ascii_lowercase().contains("application/grpc")
                    })
            }
            "h2" | "http2" | "http/2" => {
                ex.http_version
                    .as_deref()
                    .is_some_and(|v| v.to_ascii_lowercase().contains('2'))
                    || ex
                        .protocol_tag
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("h2"))
            }
            "sse" => ex.stream_kind == StreamKind::Sse,
            "ws" | "websocket" | "wss" => ex.stream_kind == StreamKind::WebSocket,
            "graphql" | "gql" => ex.graphql_operation().is_some(),
            "proto" | "protobuf" => {
                ex.protocol_tag
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains("proto"))
                    || ex.decoded_request_type.is_some()
                    || ex.decoded_response_type.is_some()
            }
            "tls" | "tunnel" => {
                ex.method.eq_ignore_ascii_case("CONNECT") || ex.action == CaptureAction::Tunnel
            }
            "https" => ex.scheme.eq_ignore_ascii_case("https") || ex.url.starts_with("https://"),
            "http" => ex.scheme.eq_ignore_ascii_case("http") || ex.url.starts_with("http://"),
            _ => {
                ex.protocol_tag
                    .as_deref()
                    .is_some_and(|t| t.to_ascii_lowercase().contains(&p))
                    || ex
                        .http_version
                        .as_deref()
                        .is_some_and(|v| v.to_ascii_lowercase().contains(&p))
                    || ex.scheme.eq_ignore_ascii_case(&p)
            }
        };
        if matched {
            return true;
        }
    }
    false
}

fn eval_duration_filter(elapsed_ms: u64, expr: &str) -> Result<bool, String> {
    let trimmed = expr.trim();
    let (op, rest) = if let Some(r) = trimmed.strip_prefix(">=") {
        (">=", r.trim())
    } else if let Some(r) = trimmed.strip_prefix("<=") {
        ("<=", r.trim())
    } else if let Some(r) = trimmed.strip_prefix('>') {
        (">", r.trim())
    } else if let Some(r) = trimmed.strip_prefix('<') {
        ("<", r.trim())
    } else if let Some(r) = trimmed.strip_prefix('=') {
        ("=", r.trim())
    } else {
        ("=", trimmed)
    };
    let target_ms = parse_duration_ms(rest)?;
    Ok(match op {
        ">=" => elapsed_ms >= target_ms,
        "<=" => elapsed_ms <= target_ms,
        ">" => elapsed_ms > target_ms,
        "<" => elapsed_ms < target_ms,
        _ => elapsed_ms == target_ms,
    })
}

fn parse_duration_ms(raw: &str) -> Result<u64, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(ms_str) = lower.strip_suffix("ms") {
        ms_str
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| *n >= 0.0 && n.is_finite())
            .map(|n| n.round() as u64)
            .ok_or_else(|| format!("Invalid duration `{raw}`"))
    } else if let Some(s_str) = lower.strip_suffix('s') {
        s_str
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| *n >= 0.0 && n.is_finite())
            .map(|n| (n * 1000.0).round() as u64)
            .ok_or_else(|| format!("Invalid duration `{raw}`"))
    } else {
        lower
            .parse::<u64>()
            .map_err(|_| format!("Invalid duration `{raw}`"))
    }
}

fn eval_has_filter(ex: &CapturedExchange, expr: &str) -> Result<bool, String> {
    let key = expr.trim().to_ascii_lowercase();
    match key.as_str() {
        "rewrite" | "rewritten" | "rule" => Ok(ex.action == CaptureAction::Rewritten
            || !ex.matched_rules.is_empty()
            || ex.original_request_body.is_some()
            || ex.original_response_body.is_some()),
        "mock" | "mocked" => Ok(ex.action == CaptureAction::Mocked),
        "mitm" => Ok(ex.action == CaptureAction::Mitm),
        "frames" | "stream" => Ok(ex.is_stream()),
        "trailers" => Ok(!ex.response_trailers.is_empty()),
        "body" => Ok(!ex.request_body.is_empty()
            || !ex.response_body.is_empty()
            || ex.decoded_request_body.is_some()
            || ex.decoded_response_body.is_some()),
        "proto" | "decoded" => {
            Ok(ex.decoded_request_body.is_some() || ex.decoded_response_body.is_some())
        }
        "error" => Ok(ex.status.is_some_and(|c| c >= 400)
            || extract_grpc_status(&[&ex.response_headers, &ex.response_trailers])
                .is_some_and(|g| !g.is_ok())),
        _ => Err(format!("Unknown `has:` filter `{expr}`")),
    }
}

fn metadata_copy(ex: &CapturedExchange) -> CapturedExchange {
    CapturedExchange {
        id: ex.id,
        method: ex.method.clone(),
        url: ex.url.clone(),
        host: ex.host.clone(),
        path: ex.path.clone(),
        status: ex.status,
        client_ip: ex.client_ip.clone(),
        client_process: ex.client_process.clone(),
        request_headers: ex.request_headers.clone(),
        response_headers: ex.response_headers.clone(),
        response_trailers: ex.response_trailers.clone(),
        http_version: ex.http_version.clone(),
        protocol_tag: ex.protocol_tag.clone(),
        note: ex.note.clone(),
        ..CapturedExchange::default()
    }
}

fn matches_plain_term(ex: &CapturedExchange, term: &str, body_search: bool) -> bool {
    let needle = term.to_ascii_lowercase();
    if needle.is_empty() {
        return true;
    }
    let contains = |hay: &str| hay.to_ascii_lowercase().contains(&needle);

    if contains(&ex.url)
        || contains(&ex.host)
        || contains(&ex.path)
        || contains(&ex.method)
        || contains(&ex.client_ip)
        || ex.status.is_some_and(|code| code.to_string() == needle)
        || ex.client_process.as_deref().is_some_and(contains)
        || ex.protocol_tag.as_deref().is_some_and(contains)
        || ex.note.as_deref().is_some_and(contains)
        || ex
            .request_headers
            .iter()
            .any(|h| contains(&h.name) || contains(&h.value))
        || ex
            .response_headers
            .iter()
            .any(|h| contains(&h.name) || contains(&h.value))
        || ex
            .response_trailers
            .iter()
            .any(|h| contains(&h.name) || contains(&h.value))
        || ex.http_version.as_deref().is_some_and(contains)
    {
        return true;
    }

    if !body_search {
        return false;
    }

    contains(&ex.request_body)
        || contains(&ex.response_body)
        || ex.decoded_request_body.as_deref().is_some_and(contains)
        || ex.decoded_response_body.as_deref().is_some_and(contains)
        || ex.frames.iter().any(|f| contains(&f.payload))
}

fn split_search_tokens(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Parses OpenAI / Anthropic / Gemini streaming SSE JSON delta frames into an
/// aggregated `LlmTranscript` without external crate dependencies.
pub fn parse_llm_sse_transcript(ex: &CapturedExchange) -> Option<LlmTranscript> {
    let is_sse = ex.stream_kind == StreamKind::Sse
        || ex.response_headers.iter().any(|h| {
            h.name.eq_ignore_ascii_case("content-type")
                && h.value.to_ascii_lowercase().contains("text/event-stream")
        });
    if !is_sse {
        return None;
    }

    let mut raw_payloads: Vec<&str> = Vec::new();
    if !ex.frames.is_empty() {
        for frame in &ex.frames {
            let trimmed = frame.payload.trim();
            let data = trimmed
                .strip_prefix("data:")
                .map(str::trim)
                .unwrap_or(trimmed);
            if !data.is_empty() && data != "[DONE]" {
                raw_payloads.push(data);
            }
        }
    } else if !ex.response_body.is_empty() {
        for line in ex.response_body.lines() {
            if let Some(rest) = line.trim().strip_prefix("data:") {
                let data = rest.trim();
                if !data.is_empty() && data != "[DONE]" {
                    raw_payloads.push(data);
                }
            }
        }
    }

    if raw_payloads.is_empty() {
        return None;
    }

    let mut provider: Option<&'static str> = None;
    let mut model: Option<String> = None;
    let mut thinking_text = String::new();
    let mut assistant_text = String::new();
    let mut tool_calls: Vec<(usize, LlmToolCall)> = Vec::new();
    let mut usage = LlmUsage::default();
    let mut finish_reason: Option<String> = None;
    let mut chunk_count = 0usize;

    for payload in raw_payloads {
        let Some(val) = parse_json(payload) else {
            continue;
        };

        // 1. OpenAI Chat Completions (`choices` array)
        if let Some(choices) = val.get("choices").and_then(JsonVal::as_array) {
            provider.get_or_insert("OpenAI");
            chunk_count += 1;
            if let Some(m) = val.get("model").and_then(JsonVal::as_str)
                && !m.is_empty()
            {
                model = Some(m.to_owned());
            }
            if let Some(u) = val.get("usage") {
                merge_openai_usage(u, &mut usage);
            }
            for choice in choices {
                if let Some(reason) = choice.get("finish_reason").and_then(JsonVal::as_str)
                    && !reason.is_empty()
                {
                    finish_reason = Some(reason.to_owned());
                }
                if let Some(delta) = choice.get("delta") {
                    if let Some(text) = delta.get("content").and_then(JsonVal::as_str) {
                        assistant_text.push_str(text);
                    }
                    if let Some(reasoning) =
                        delta.get("reasoning_content").and_then(JsonVal::as_str)
                    {
                        thinking_text.push_str(reasoning);
                    }
                    if let Some(calls) = delta.get("tool_calls").and_then(JsonVal::as_array) {
                        for (pos, tc) in calls.iter().enumerate() {
                            let idx = tc
                                .get("index")
                                .and_then(JsonVal::as_u64)
                                .map(|n| n as usize)
                                .unwrap_or(pos);
                            let entry = get_or_insert_tool_call(&mut tool_calls, idx);
                            if let Some(id) = tc.get("id").and_then(JsonVal::as_str)
                                && !id.is_empty()
                            {
                                entry.id = Some(id.to_owned());
                            }
                            if let Some(func) = tc.get("function") {
                                if let Some(name) = func.get("name").and_then(JsonVal::as_str)
                                    && !name.is_empty()
                                {
                                    entry.name.push_str(name);
                                }
                                if let Some(args) = func.get("arguments").and_then(JsonVal::as_str)
                                {
                                    entry.arguments.push_str(args);
                                }
                            }
                        }
                    }
                }
            }
            continue;
        }

        // 2. OpenAI Responses API (`type` starts with `response.`)
        if let Some(ev_type) = val.get("type").and_then(JsonVal::as_str)
            && ev_type.starts_with("response.")
        {
            provider.get_or_insert("OpenAI");
            chunk_count += 1;
            match ev_type {
                "response.output_text.delta" => {
                    if let Some(delta) = val.get("delta").and_then(JsonVal::as_str) {
                        assistant_text.push_str(delta);
                    }
                }
                "response.reasoning_summary_text.delta" => {
                    if let Some(delta) = val.get("delta").and_then(JsonVal::as_str) {
                        thinking_text.push_str(delta);
                    }
                }
                "response.output_item.added" => {
                    if let Some(item) = val.get("item")
                        && item.get("type").and_then(JsonVal::as_str) == Some("function_call")
                    {
                        let idx = val
                            .get("output_index")
                            .and_then(JsonVal::as_u64)
                            .map(|n| n as usize)
                            .unwrap_or(tool_calls.len());
                        let entry = get_or_insert_tool_call(&mut tool_calls, idx);
                        if let Some(id) = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(JsonVal::as_str)
                        {
                            entry.id = Some(id.to_owned());
                        }
                        if let Some(name) = item.get("name").and_then(JsonVal::as_str) {
                            entry.name = name.to_owned();
                        }
                    }
                }
                "response.function_call_arguments.delta" => {
                    let idx = val
                        .get("output_index")
                        .and_then(JsonVal::as_u64)
                        .map(|n| n as usize)
                        .unwrap_or_else(|| tool_calls.len().saturating_sub(1));
                    if let Some(delta) = val.get("delta").and_then(JsonVal::as_str) {
                        let entry = get_or_insert_tool_call(&mut tool_calls, idx);
                        entry.arguments.push_str(delta);
                    }
                }
                "response.completed" | "response.created" => {
                    if let Some(resp) = val.get("response") {
                        if let Some(m) = resp.get("model").and_then(JsonVal::as_str)
                            && !m.is_empty()
                        {
                            model = Some(m.to_owned());
                        }
                        if let Some(status) = resp.get("status").and_then(JsonVal::as_str)
                            && ev_type == "response.completed"
                        {
                            finish_reason = Some(status.to_owned());
                        }
                        if let Some(u) = resp.get("usage") {
                            merge_openai_usage(u, &mut usage);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        // 3. Anthropic Messages API (`message_start`, `content_block_*`, `message_delta`, `message_stop`)
        if let Some(ev_type) = val.get("type").and_then(JsonVal::as_str)
            && matches!(
                ev_type,
                "message_start"
                    | "content_block_start"
                    | "content_block_delta"
                    | "content_block_stop"
                    | "message_delta"
                    | "message_stop"
            )
        {
            provider.get_or_insert("Anthropic");
            chunk_count += 1;
            match ev_type {
                "message_start" => {
                    if let Some(msg) = val.get("message") {
                        if let Some(m) = msg.get("model").and_then(JsonVal::as_str)
                            && !m.is_empty()
                        {
                            model = Some(m.to_owned());
                        }
                        if let Some(u) = msg.get("usage")
                            && let Some(inp) = u.get("input_tokens").and_then(JsonVal::as_u64)
                        {
                            usage.input_tokens = Some(inp);
                        }
                    }
                }
                "content_block_start" => {
                    if let Some(block) = val.get("content_block")
                        && block.get("type").and_then(JsonVal::as_str) == Some("tool_use")
                    {
                        let idx = val
                            .get("index")
                            .and_then(JsonVal::as_u64)
                            .map(|n| n as usize)
                            .unwrap_or(tool_calls.len());
                        let entry = get_or_insert_tool_call(&mut tool_calls, idx);
                        if let Some(id) = block.get("id").and_then(JsonVal::as_str) {
                            entry.id = Some(id.to_owned());
                        }
                        if let Some(name) = block.get("name").and_then(JsonVal::as_str) {
                            entry.name = name.to_owned();
                        }
                    }
                }
                "content_block_delta" => {
                    if let Some(delta) = val.get("delta") {
                        match delta.get("type").and_then(JsonVal::as_str) {
                            Some("text_delta") => {
                                if let Some(text) = delta.get("text").and_then(JsonVal::as_str) {
                                    assistant_text.push_str(text);
                                }
                            }
                            Some("thinking_delta") => {
                                if let Some(th) = delta.get("thinking").and_then(JsonVal::as_str) {
                                    thinking_text.push_str(th);
                                }
                            }
                            Some("input_json_delta") => {
                                if let Some(part) =
                                    delta.get("partial_json").and_then(JsonVal::as_str)
                                {
                                    let idx = val
                                        .get("index")
                                        .and_then(JsonVal::as_u64)
                                        .map(|n| n as usize)
                                        .unwrap_or_else(|| tool_calls.len().saturating_sub(1));
                                    let entry = get_or_insert_tool_call(&mut tool_calls, idx);
                                    entry.arguments.push_str(part);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "message_delta" => {
                    if let Some(reason) = val
                        .get("delta")
                        .and_then(|d| d.get("stop_reason"))
                        .and_then(JsonVal::as_str)
                        && !reason.is_empty()
                    {
                        finish_reason = Some(reason.to_owned());
                    }
                    if let Some(out) = val
                        .get("usage")
                        .and_then(|u| u.get("output_tokens"))
                        .and_then(JsonVal::as_u64)
                    {
                        usage.output_tokens = Some(out);
                    }
                }
                _ => {}
            }
            continue;
        }

        // 4. Gemini (`candidates` array)
        if let Some(candidates) = val.get("candidates").and_then(JsonVal::as_array) {
            provider.get_or_insert("Gemini");
            chunk_count += 1;
            if let Some(m) = val.get("modelVersion").and_then(JsonVal::as_str)
                && !m.is_empty()
            {
                model = Some(m.to_owned());
            }
            if let Some(u) = val.get("usageMetadata") {
                if let Some(inp) = u.get("promptTokenCount").and_then(JsonVal::as_u64) {
                    usage.input_tokens = Some(inp);
                }
                if let Some(out) = u.get("candidatesTokenCount").and_then(JsonVal::as_u64) {
                    usage.output_tokens = Some(out);
                }
                if let Some(tot) = u.get("totalTokenCount").and_then(JsonVal::as_u64) {
                    usage.total_tokens = Some(tot);
                }
            }
            for cand in candidates {
                if let Some(reason) = cand.get("finishReason").and_then(JsonVal::as_str)
                    && !reason.is_empty()
                {
                    finish_reason = Some(reason.to_owned());
                }
                if let Some(parts) = cand
                    .get("content")
                    .and_then(|c| c.get("parts"))
                    .and_then(JsonVal::as_array)
                {
                    for part in parts {
                        if let Some(text) = part.get("text").and_then(JsonVal::as_str) {
                            if part.get("thought").and_then(JsonVal::as_bool) == Some(true) {
                                thinking_text.push_str(text);
                            } else {
                                assistant_text.push_str(text);
                            }
                        }
                        if let Some(fc) = part.get("functionCall")
                            && let Some(name) = fc.get("name").and_then(JsonVal::as_str)
                        {
                            let args = fc
                                .get("args")
                                .map(JsonVal::to_compact_json)
                                .unwrap_or_else(|| "{}".to_owned());
                            let idx = tool_calls.len();
                            tool_calls.push((
                                idx,
                                LlmToolCall {
                                    id: fc.get("id").and_then(JsonVal::as_str).map(str::to_owned),
                                    name: name.to_owned(),
                                    arguments: args,
                                },
                            ));
                        }
                    }
                }
            }
        }
    }

    let provider = provider?;
    if chunk_count == 0 {
        return None;
    }

    // Fallback model extraction from request body JSON or Gemini URL path
    if model.is_none() {
        model = extract_model_fallback(ex);
    }

    if usage.total_tokens.is_none()
        && let (Some(i), Some(o)) = (usage.input_tokens, usage.output_tokens)
    {
        usage.total_tokens = Some(i + o);
    }

    tool_calls.sort_by_key(|(idx, _)| *idx);
    let tool_calls: Vec<LlmToolCall> = tool_calls.into_iter().map(|(_, tc)| tc).collect();

    Some(LlmTranscript {
        provider,
        model,
        thinking_text,
        assistant_text,
        tool_calls,
        usage: (!usage.is_empty()).then_some(usage),
        finish_reason,
        chunk_count,
    })
}

fn merge_openai_usage(u: &JsonVal, usage: &mut LlmUsage) {
    if let Some(inp) = u
        .get("prompt_tokens")
        .or_else(|| u.get("input_tokens"))
        .and_then(JsonVal::as_u64)
    {
        usage.input_tokens = Some(inp);
    }
    if let Some(out) = u
        .get("completion_tokens")
        .or_else(|| u.get("output_tokens"))
        .and_then(JsonVal::as_u64)
    {
        usage.output_tokens = Some(out);
    }
    if let Some(tot) = u.get("total_tokens").and_then(JsonVal::as_u64) {
        usage.total_tokens = Some(tot);
    }
}

fn get_or_insert_tool_call(calls: &mut Vec<(usize, LlmToolCall)>, idx: usize) -> &mut LlmToolCall {
    if let Some(pos) = calls.iter().position(|(i, _)| *i == idx) {
        return &mut calls[pos].1;
    }
    let pos = calls.len();
    calls.push((idx, LlmToolCall::default()));
    &mut calls[pos].1
}

fn extract_model_fallback(ex: &CapturedExchange) -> Option<String> {
    if let Some(val) = parse_json(&ex.request_body)
        && let Some(m) = val.get("model").and_then(JsonVal::as_str)
        && !m.trim().is_empty()
    {
        return Some(m.trim().to_owned());
    }
    // Gemini paths look like `/v1beta/models/gemini-2.5-pro:streamGenerateContent`
    if let Some((_, rest)) = ex.path.split_once("/models/") {
        let candidate = rest.split([':', '?', '/']).next().unwrap_or("").trim();
        if !candidate.is_empty() {
            return Some(candidate.to_owned());
        }
    }
    None
}

// ── Minimal zero-dependency JSON parser for I/O-free UI helpers ──────────────

#[derive(Clone, Debug, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Array(Vec<JsonVal>),
    Object(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn get(&self, key: &str) -> Option<&JsonVal> {
        match self {
            Self::Object(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Number(n) if *n >= 0.0 && n.is_finite() => Some(*n as u64),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    fn to_compact_json(&self) -> String {
        match self {
            Self::Null => "null".to_owned(),
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => {
                if n.fract() == 0.0 && *n >= i64::MIN as f64 && *n <= i64::MAX as f64 {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            Self::Str(s) => escape_json_str(s),
            Self::Array(items) => {
                let inner: Vec<String> = items.iter().map(Self::to_compact_json).collect();
                format!("[{}]", inner.join(","))
            }
            Self::Object(pairs) => {
                let inner: Vec<String> = pairs
                    .iter()
                    .map(|(k, v)| format!("{}:{}", escape_json_str(k), v.to_compact_json()))
                    .collect();
                format!("{{{}}}", inner.join(","))
            }
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn parse_json(input: &str) -> Option<JsonVal> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos == parser.bytes.len() {
        Some(val)
    } else {
        None
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Option<JsonVal> {
        self.skip_ws();
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonVal::Str),
            b't' => self.parse_literal(b"true", JsonVal::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonVal::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonVal::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_literal(&mut self, lit: &[u8], val: JsonVal) -> Option<JsonVal> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Some(val)
        } else {
            None
        }
    }

    fn parse_number(&mut self) -> Option<JsonVal> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while let Some(b'0'..=b'9') = self.peek() {
            self.pos += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while let Some(b'0'..=b'9') = self.peek() {
                self.pos += 1;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let n = s.parse::<f64>().ok()?;
        Some(JsonVal::Number(n))
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Some(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos)?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            let combined =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            out.push(char::from_u32(combined)?);
                        } else {
                            out.push(char::from_u32(code as u32)?);
                        }
                    }
                    _ => return None,
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..]).ok()?;
                let ch = rest.chars().next()?;
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        None
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.bytes.get(self.pos..self.pos + 4)?;
        let s = std::str::from_utf8(slice).ok()?;
        let val = u16::from_str_radix(s, 16).ok()?;
        self.pos += 4;
        Some(val)
    }

    fn parse_array(&mut self) -> Option<JsonVal> {
        self.pos += 1; // '['
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(JsonVal::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(JsonVal::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self) -> Option<JsonVal> {
        self.pos += 1; // '{'
        self.skip_ws();
        let mut pairs = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Some(JsonVal::Object(pairs));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value()?;
            pairs.push((key, val));
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Some(JsonVal::Object(pairs));
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_domain::{FrameDirection, StreamFrame};

    fn make_exchange() -> CapturedExchange {
        CapturedExchange {
            id: 42,
            method: "POST".into(),
            host: "api.example.test".into(),
            path: "/v1/orders".into(),
            url: "https://api.example.test/v1/orders".into(),
            status: Some(200),
            request_headers: vec![CaptureHeader {
                name: "X-Trace-Id".into(),
                value: "trace-9981".into(),
            }],
            request_body: r#"{"secret_req":"alpha-payload"}"#.into(),
            response_body: r#"{"secret_resp":"beta-payload"}"#.into(),
            decoded_request_body: Some(r#"{"decoded_req_key":"gamma-proto"}"#.into()),
            decoded_response_body: Some(r#"{"decoded_resp_key":"delta-proto"}"#.into()),
            ..CapturedExchange::default()
        }
    }

    #[test]
    fn full_body_search_toggles_body_fields_cleanly() {
        let ex = make_exchange();
        // Metadata matches even when body_search is off
        assert_eq!(
            matches_capture_search(&ex, "api.example.test", false, false),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&ex, "trace-9981", false, false),
            Ok(true)
        );
        assert_eq!(matches_capture_search(&ex, "POST", false, false), Ok(true));

        // Body fields do NOT match when body_search is off
        assert_eq!(
            matches_capture_search(&ex, "alpha-payload", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(&ex, "beta-payload", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(&ex, "gamma-proto", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(&ex, "delta-proto", false, false),
            Ok(false)
        );

        // All four body fields DO match when body_search is on
        assert_eq!(
            matches_capture_search(&ex, "alpha-payload", false, true),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&ex, "beta-payload", false, true),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&ex, "gamma-proto", false, true),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&ex, "delta-proto", false, true),
            Ok(true)
        );

        // Regex mode with body_search also finds decoded_request_body and reports invalid regex
        assert_eq!(
            matches_capture_search(&ex, "gamma-p.*o", true, true),
            Ok(true)
        );
        assert!(matches_capture_search(&ex, "[invalid", true, true).is_err());
    }

    #[test]
    fn extracts_grpc_status_and_percent_decoded_message() -> Result<(), String> {
        let ok_headers = vec![CaptureHeader {
            name: "Grpc-Status".into(),
            value: "0".into(),
        }];
        let ok = extract_grpc_status(&[&ok_headers]).ok_or("expected grpc status 0")?;
        assert_eq!(ok.code, 0);
        assert_eq!(ok.name, "OK");
        assert!(ok.is_ok());
        assert_eq!(ok.message, None);

        let err_headers = vec![
            CaptureHeader {
                name: "grpc-status".into(),
                value: "7".into(),
            },
            CaptureHeader {
                name: "grpc-message".into(),
                value: "missing%20bearer%20token".into(),
            },
        ];
        let err = extract_grpc_status(&[&err_headers]).ok_or("expected grpc status 7")?;
        assert_eq!(err.code, 7);
        assert_eq!(err.name, "PERMISSION_DENIED");
        assert!(!err.is_ok());
        assert_eq!(err.message.as_deref(), Some("missing bearer token"));
        Ok(())
    }

    #[test]
    fn parses_openai_sse_transcript_with_tool_calls_and_usage() -> Result<(), String> {
        let ex = CapturedExchange {
            stream_kind: StreamKind::Sse,
            request_body: r#"{"model":"gpt-4.1","stream":true}"#.into(),
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 100,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"id":"chatcmpl-1","choices":[{"delta":{"role":"assistant","content":"Hello "}}]}"#.into(),
                    bytes: 80,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 210,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"id":"chatcmpl-1","choices":[{"delta":{"content":"Vela!","tool_calls":[{"index":0,"id":"call_1","function":{"name":"lookup","arguments":"{\"id\":"}}]}}]}"#.into(),
                    bytes: 120,
                },
                StreamFrame {
                    seq: 3,
                    offset_ms: 350,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"id":"chatcmpl-1","choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"42}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":12,"completion_tokens":18,"total_tokens":30}}"#.into(),
                    bytes: 140,
                },
                StreamFrame {
                    seq: 4,
                    offset_ms: 360,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: "[DONE]".into(),
                    bytes: 6,
                },
            ],
            ..CapturedExchange::default()
        };

        let t = parse_llm_sse_transcript(&ex).ok_or("should parse openai transcript")?;
        assert_eq!(t.provider, "OpenAI");
        assert_eq!(t.model.as_deref(), Some("gpt-4.1"));
        assert_eq!(t.assistant_text, "Hello Vela!");
        assert_eq!(t.tool_calls.len(), 1);
        assert_eq!(t.tool_calls[0].id.as_deref(), Some("call_1"));
        assert_eq!(t.tool_calls[0].name, "lookup");
        assert_eq!(t.tool_calls[0].arguments, r#"{"id":42}"#);
        assert_eq!(t.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(
            t.usage,
            Some(LlmUsage {
                input_tokens: Some(12),
                output_tokens: Some(18),
                total_tokens: Some(30),
            })
        );
        assert_eq!(t.chunk_count, 3);
        Ok(())
    }

    #[test]
    fn parses_anthropic_sse_transcript() -> Result<(), String> {
        let ex = CapturedExchange {
            stream_kind: StreamKind::Sse,
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 50,
                    direction: FrameDirection::Event,
                    event_type: Some("message_start".into()),
                    opcode: "sse".into(),
                    payload: r#"{"type":"message_start","message":{"model":"claude-sonnet-4-5","usage":{"input_tokens":40}}}"#.into(),
                    bytes: 90,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 110,
                    direction: FrameDirection::Event,
                    event_type: Some("content_block_delta".into()),
                    opcode: "sse".into(),
                    payload: r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Streaming ok."}}"#.into(),
                    bytes: 95,
                },
                StreamFrame {
                    seq: 3,
                    offset_ms: 180,
                    direction: FrameDirection::Event,
                    event_type: Some("content_block_start".into()),
                    opcode: "sse".into(),
                    payload: r#"{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_weather"}}"#.into(),
                    bytes: 110,
                },
                StreamFrame {
                    seq: 4,
                    offset_ms: 220,
                    direction: FrameDirection::Event,
                    event_type: Some("content_block_delta".into()),
                    opcode: "sse".into(),
                    payload: r#"{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":\"Tokyo\"}"}}"#.into(),
                    bytes: 110,
                },
                StreamFrame {
                    seq: 5,
                    offset_ms: 260,
                    direction: FrameDirection::Event,
                    event_type: Some("message_delta".into()),
                    opcode: "sse".into(),
                    payload: r#"{"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":25}}"#.into(),
                    bytes: 90,
                },
            ],
            ..CapturedExchange::default()
        };

        let t = parse_llm_sse_transcript(&ex).ok_or("should parse anthropic transcript")?;
        assert_eq!(t.provider, "Anthropic");
        assert_eq!(t.model.as_deref(), Some("claude-sonnet-4-5"));
        assert_eq!(t.assistant_text, "Streaming ok.");
        assert_eq!(t.tool_calls.len(), 1);
        assert_eq!(t.tool_calls[0].name, "get_weather");
        assert_eq!(t.tool_calls[0].arguments, r#"{"city":"Tokyo"}"#);
        assert_eq!(t.usage.and_then(|u| u.total_tokens), Some(65));
        Ok(())
    }

    #[test]
    fn parses_gemini_sse_transcript() -> Result<(), String> {
        let ex = CapturedExchange {
            stream_kind: StreamKind::Sse,
            path: "/v1beta/models/gemini-2.5-pro:streamGenerateContent?alt=sse".into(),
            frames: vec![
                StreamFrame {
                    seq: 1,
                    offset_ms: 80,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"candidates":[{"content":{"parts":[{"text":"Gemini "}]},"finishReason":""}]}"#.into(),
                    bytes: 70,
                },
                StreamFrame {
                    seq: 2,
                    offset_ms: 190,
                    direction: FrameDirection::Event,
                    event_type: Some("message".into()),
                    opcode: "sse".into(),
                    payload: r#"{"candidates":[{"content":{"parts":[{"text":"works!"},{"functionCall":{"name":"search","args":{"q":"vela"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":14,"totalTokenCount":24}}"#.into(),
                    bytes: 180,
                },
            ],
            ..CapturedExchange::default()
        };

        let t = parse_llm_sse_transcript(&ex).ok_or("should parse gemini transcript")?;
        assert_eq!(t.provider, "Gemini");
        assert_eq!(t.model.as_deref(), Some("gemini-2.5-pro"));
        assert_eq!(t.assistant_text, "Gemini works!");
        assert_eq!(t.tool_calls.len(), 1);
        assert_eq!(t.tool_calls[0].name, "search");
        assert_eq!(t.tool_calls[0].arguments, r#"{"q":"vela"}"#);
        assert_eq!(t.usage.and_then(|u| u.total_tokens), Some(24));
        Ok(())
    }

    #[test]
    fn steps_selection_with_bounds() {
        let ids = [9, 7, 6, 5];
        assert_eq!(step_selection(&ids, None, 1), Some((0, 9)));
        assert_eq!(step_selection(&ids, None, -1), Some((3, 5)));
        assert_eq!(step_selection(&ids, Some(9), -1), Some((0, 9)));
        assert_eq!(step_selection(&ids, Some(9), 1), Some((1, 7)));
        assert_eq!(step_selection(&ids, Some(5), 1), Some((3, 5)));
        assert_eq!(step_selection(&[], None, 1), None);
    }

    #[test]
    fn structured_filter_dsl_and_negation() {
        let slow_grpc_err = CapturedExchange {
            id: 101,
            method: "POST".into(),
            host: "rpc.openai.com".into(),
            path: "/user.v1.UserService/GetProfile".into(),
            url: "https://rpc.openai.com/user.v1.UserService/GetProfile".into(),
            status: Some(503),
            elapsed_ms: 820,
            action: CaptureAction::Rewritten,
            protocol_tag: Some("gRPC".into()),
            http_version: Some("HTTP/2".into()),
            ..CapturedExchange::default()
        };
        let fast_mock = CapturedExchange {
            id: 102,
            method: "GET".into(),
            host: "telemetry.example.com".into(),
            path: "/v1/ping".into(),
            url: "https://telemetry.example.com/v1/ping".into(),
            status: Some(200),
            elapsed_ms: 12,
            action: CaptureAction::Mocked,
            ..CapturedExchange::default()
        };

        assert_eq!(
            matches_capture_search(&slow_grpc_err, "status:5xx", false, false),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&slow_grpc_err, "status:>=400", false, false),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&fast_mock, "status:>=400", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(&fast_mock, "status:200", false, false),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(
                &slow_grpc_err,
                "method:POST host:*.openai.com protocol:grpc duration:>500ms has:rewrite",
                false,
                false
            ),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&slow_grpc_err, "duration:>1s", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(&fast_mock, "has:mock", false, false),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&fast_mock, "!host:telemetry.*", false, false),
            Ok(false)
        );
        assert_eq!(
            matches_capture_search(
                &slow_grpc_err,
                "!host:telemetry.* !status:200",
                false,
                false
            ),
            Ok(true)
        );
        assert_eq!(
            matches_capture_search(&fast_mock, "!status:200", false, false),
            Ok(false)
        );
        assert!(matches_capture_search(&fast_mock, "duration:>abc", false, false).is_err());
    }

    #[test]
    fn column_sorting_toggles_and_orders_correctly() {
        let a = CapturedExchange {
            id: 1,
            host: "b.example.test".into(),
            path: "/slow".into(),
            status: Some(500),
            response_bytes: 100,
            elapsed_ms: 900,
            ..CapturedExchange::default()
        };
        let b = CapturedExchange {
            id: 2,
            host: "a.example.test".into(),
            path: "/fast".into(),
            status: Some(200),
            response_bytes: 500,
            elapsed_ms: 40,
            ..CapturedExchange::default()
        };

        let mut sort = CaptureSort::default();
        sort.toggle(CaptureSortColumn::Duration);
        assert_eq!(sort.column, CaptureSortColumn::Duration);
        assert_eq!(sort.direction, SortDirection::Asc);
        assert_eq!(sort.indicator(CaptureSortColumn::Duration), " ↑");

        let mut rows = vec![&a, &b];
        sort_exchanges(&mut rows, sort);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1]);

        sort.toggle(CaptureSortColumn::Duration);
        assert_eq!(sort.direction, SortDirection::Desc);
        assert_eq!(sort.indicator(CaptureSortColumn::Duration), " ↓");
        sort_exchanges(&mut rows, sort);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 2]);

        sort.toggle(CaptureSortColumn::Duration);
        assert_eq!(sort.column, CaptureSortColumn::Default);
        assert_eq!(sort.indicator(CaptureSortColumn::Duration), "");

        let mut by_size = CaptureSort::default();
        by_size.toggle(CaptureSortColumn::Size);
        sort_exchanges(&mut rows, by_size);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![1, 2]);

        let mut by_url = CaptureSort::default();
        by_url.toggle(CaptureSortColumn::Url);
        sort_exchanges(&mut rows, by_url);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1]);

        let mut by_status = CaptureSort::default();
        by_status.toggle(CaptureSortColumn::Status);
        sort_exchanges(&mut rows, by_status);
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), vec![2, 1]);
    }

    #[test]
    fn plugin_attribution_and_sse_detection_helpers() {
        let mut ex = CapturedExchange {
            stream_kind: StreamKind::None,
            response_headers: vec![CaptureHeader {
                name: "Content-Type".into(),
                value: "text/event-stream; charset=utf-8".into(),
            }],
            ..CapturedExchange::default()
        };
        assert!(is_sse_exchange(&ex));
        assert_eq!(external_plugin_badge(&ex), None);

        ex.decoded_by = Some("MsgPack Decoder".into());
        ex.decoded_by_id = Some("ext.msgpack".into());
        assert_eq!(
            external_plugin_badge(&ex).as_deref(),
            Some("Plugin · MsgPack Decoder")
        );
    }
}
