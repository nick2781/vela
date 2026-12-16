//! Pure, stateless developer codec & cryptographic helpers shared by `vela-plugin` and `vela-ui`.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;
type HmacSha384 = Hmac<Sha384>;
type HmacSha512 = Hmac<Sha512>;

// ─────────────────────────────────────────────────────────────────────────────
// URL encode / decode & query string parser
// ─────────────────────────────────────────────────────────────────────────────

/// Percent-encodes all bytes except RFC 3986 unreserved characters (`A-Z a-z 0-9 - _ . ~`).
pub fn url_encode_component(input: &str) -> String {
    percent_encode_bytes(input.as_bytes(), is_unreserved_byte)
}

/// Percent-encodes a full URI while preserving structural URI delimiters.
pub fn url_encode_uri(input: &str) -> String {
    percent_encode_bytes(input.as_bytes(), is_uri_safe_byte)
}

/// Percent-decodes `%XX` sequences into a UTF-8 string.
pub fn url_decode(input: &str) -> Result<String, String> {
    percent_decode_bytes(input, false)
}

/// Decodes a URL query component (treating `+` as space, then decoding `%XX`).
pub fn url_decode_query_component(input: &str) -> Result<String, String> {
    percent_decode_bytes(input, true)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryParam {
    pub key: String,
    pub value: String,
}

/// Parses query parameters from either a full URL (`https://host/p?a=1&b=2#h`) or raw query string.
pub fn parse_query_params(input: &str) -> Vec<QueryParam> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
    let query = if let Some((_, q)) = without_fragment.split_once('?') {
        q
    } else if without_fragment.contains("://") {
        return Vec::new();
    } else {
        without_fragment.trim_start_matches('?')
    };
    if query.is_empty() {
        return Vec::new();
    }
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
            let key = url_decode_query_component(raw_k).unwrap_or_else(|_| raw_k.to_owned());
            let value = url_decode_query_component(raw_v).unwrap_or_else(|_| raw_v.to_owned());
            QueryParam { key, value }
        })
        .collect()
}

fn is_unreserved_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
}

fn is_uri_safe_byte(b: u8) -> bool {
    is_unreserved_byte(b)
        || matches!(
            b,
            b':' | b'/'
                | b'?'
                | b'#'
                | b'['
                | b']'
                | b'@'
                | b'!'
                | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
        )
}

fn percent_encode_bytes(bytes: &[u8], keep: fn(u8) -> bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if keep(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[(b >> 4) as usize]));
            out.push(char::from(HEX[(b & 0x0f) as usize]));
        }
    }
    out
}

fn percent_decode_bytes(input: &str, plus_as_space: bool) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(format!("Incomplete percent-escape at byte {i}"));
                }
                let hi = hex_nibble(bytes[i + 1])
                    .ok_or_else(|| format!("Invalid hex escape at byte {i}"))?;
                let lo = hex_nibble(bytes[i + 2])
                    .ok_or_else(|| format!("Invalid hex escape at byte {i}"))?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|e| format!("Decoded bytes are not valid UTF-8: {e}"))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Base64 (Standard & URL-Safe)
// ─────────────────────────────────────────────────────────────────────────────

/// Encodes UTF-8 text as Standard Base64 (`url_safe = false`) or URL-safe Base64 without padding (`url_safe = true`).
pub fn base64_encode(input: &str, url_safe: bool) -> String {
    if url_safe {
        URL_SAFE_NO_PAD.encode(input.as_bytes())
    } else {
        STANDARD.encode(input.as_bytes())
    }
}

/// Decodes Standard or URL-safe Base64 (with or without `=` padding) into raw bytes.
pub fn base64_decode_bytes(input: &str, url_safe: bool) -> Result<Vec<u8>, String> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if url_safe {
        URL_SAFE_NO_PAD
            .decode(&cleaned)
            .or_else(|_| URL_SAFE.decode(&cleaned))
            .map_err(|e| format!("Invalid URL-safe Base64: {e}"))
    } else {
        STANDARD
            .decode(&cleaned)
            .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
            .map_err(|e| format!("Invalid Base64: {e}"))
    }
}

/// Decodes Standard or URL-safe Base64 into a UTF-8 string.
pub fn base64_decode(input: &str, url_safe: bool) -> Result<String, String> {
    let bytes = base64_decode_bytes(input, url_safe)?;
    String::from_utf8(bytes).map_err(|e| format!("Decoded Base64 is not valid UTF-8: {e}"))
}

// ─────────────────────────────────────────────────────────────────────────────
// JWT Decode, HMAC Verify, and Encode / Sign
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum JwtAlgorithm {
    #[default]
    Hs256,
    Hs384,
    Hs512,
    None,
}

impl JwtAlgorithm {
    pub const ALL: [Self; 4] = [Self::Hs256, Self::Hs384, Self::Hs512, Self::None];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hs256 => "HS256",
            Self::Hs384 => "HS384",
            Self::Hs512 => "HS512",
            Self::None => "none",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "HS256" => Some(Self::Hs256),
            "HS384" => Some(Self::Hs384),
            "HS512" => Some(Self::Hs512),
            "NONE" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JwtDecoded {
    pub header_json: String,
    pub payload_json: String,
    pub algorithm: String,
    pub issued_at: Option<i64>,
    pub not_before: Option<i64>,
    pub expires_at: Option<i64>,
    pub is_expired: Option<bool>,
    pub signature_b64: String,
    pub raw_token: String,
}

/// Decodes a JWT (optionally prefixed with `Bearer `) using current system UTC time for expiry checks.
pub fn decode_jwt(token: &str) -> Result<JwtDecoded, String> {
    let now_secs = current_unix_seconds();
    decode_jwt_at(token, now_secs)
}

/// Decodes a JWT and evaluates `is_expired` against the caller-provided Unix timestamp in seconds.
pub fn decode_jwt_at(token: &str, now_secs: i64) -> Result<JwtDecoded, String> {
    let raw = strip_bearer_prefix(token);
    let mut parts = raw.split('.');
    let header_b64 = parts.next().filter(|s| !s.is_empty()).ok_or_else(|| {
        "JWT must have 3 dot-separated segments (header.payload.signature)".to_owned()
    })?;
    let payload_b64 = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "JWT is missing payload segment".to_owned())?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| "JWT is missing signature segment".to_owned())?;
    if parts.next().is_some() {
        return Err("JWT must have exactly 3 dot-separated segments".to_owned());
    }

    let header_str =
        base64_decode(header_b64, true).map_err(|e| format!("Invalid JWT header Base64: {e}"))?;
    let payload_str =
        base64_decode(payload_b64, true).map_err(|e| format!("Invalid JWT payload Base64: {e}"))?;

    let header_val: Value =
        serde_json::from_str(&header_str).map_err(|e| format!("Invalid JWT header JSON: {e}"))?;
    let payload_val: Value =
        serde_json::from_str(&payload_str).map_err(|e| format!("Invalid JWT payload JSON: {e}"))?;

    if !header_val.is_object() {
        return Err("JWT header must be a JSON object".to_owned());
    }
    if !payload_val.is_object() {
        return Err("JWT payload must be a JSON object".to_owned());
    }

    let algorithm = header_val
        .get("alg")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();
    let issued_at = extract_claim_i64(&payload_val, "iat");
    let not_before = extract_claim_i64(&payload_val, "nbf");
    let expires_at = extract_claim_i64(&payload_val, "exp");
    let is_expired = expires_at.map(|exp| now_secs >= exp);

    let header_json = serde_json::to_string_pretty(&header_val).unwrap_or(header_str);
    let payload_json = serde_json::to_string_pretty(&payload_val).unwrap_or(payload_str);

    Ok(JwtDecoded {
        header_json,
        payload_json,
        algorithm,
        issued_at,
        not_before,
        expires_at,
        is_expired,
        signature_b64: sig_b64.to_owned(),
        raw_token: raw.to_owned(),
    })
}

/// Verifies an `HS256`, `HS384`, or `HS512` JWT signature using constant-time HMAC comparison.
pub fn verify_jwt_hmac(token: &str, secret: &str) -> Result<bool, String> {
    let raw = strip_bearer_prefix(token);
    let decoded = decode_jwt(raw)?;
    let alg = JwtAlgorithm::parse(&decoded.algorithm).ok_or_else(|| {
        format!(
            "HMAC verification only supports HS256/HS384/HS512 (token alg is `{}`)",
            decoded.algorithm
        )
    })?;
    if matches!(alg, JwtAlgorithm::None) {
        return Err("Token uses `alg: none` and has no HMAC signature to verify".to_owned());
    }
    let Some((signing_input, sig_b64)) = raw.rsplit_once('.') else {
        return Err("Malformed JWT".to_owned());
    };
    let sig_bytes = base64_decode_bytes(sig_b64, true)
        .map_err(|e| format!("Invalid JWT signature Base64: {e}"))?;
    verify_hmac_bytes(alg, secret.as_bytes(), signing_input.as_bytes(), &sig_bytes)
}

/// Encodes and signs a JWT from header & payload JSON strings using `HS256`, `HS384`, `HS512`, or `none`.
pub fn encode_jwt(
    header_json: &str,
    payload_json: &str,
    secret: &str,
    alg: JwtAlgorithm,
) -> Result<String, String> {
    let mut header_val: Value = if header_json.trim().is_empty() {
        serde_json::json!({ "alg": alg.as_str(), "typ": "JWT" })
    } else {
        serde_json::from_str(header_json).map_err(|e| format!("Invalid header JSON: {e}"))?
    };
    let header_obj = header_val
        .as_object_mut()
        .ok_or_else(|| "JWT header must be a JSON object".to_owned())?;
    header_obj.insert("alg".into(), Value::String(alg.as_str().into()));
    header_obj
        .entry("typ".to_owned())
        .or_insert_with(|| Value::String("JWT".into()));

    let payload_val: Value =
        serde_json::from_str(payload_json).map_err(|e| format!("Invalid payload JSON: {e}"))?;
    if !payload_val.is_object() {
        return Err("JWT payload must be a JSON object".to_owned());
    }

    let header_compact =
        serde_json::to_string(&header_val).map_err(|e| format!("Header serialize error: {e}"))?;
    let payload_compact =
        serde_json::to_string(&payload_val).map_err(|e| format!("Payload serialize error: {e}"))?;

    let header_b64 = URL_SAFE_NO_PAD.encode(header_compact.as_bytes());
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload_compact.as_bytes());
    let signing_input = format!("{header_b64}.{payload_b64}");

    let sig_b64 = match alg {
        JwtAlgorithm::None => String::new(),
        JwtAlgorithm::Hs256 | JwtAlgorithm::Hs384 | JwtAlgorithm::Hs512 => {
            let mac = sign_hmac_bytes(alg, secret.as_bytes(), signing_input.as_bytes())?;
            URL_SAFE_NO_PAD.encode(&mac)
        }
    };

    Ok(format!("{signing_input}.{sig_b64}"))
}

fn strip_bearer_prefix(token: &str) -> &str {
    let trimmed = token.trim();
    if trimmed.len() > 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
        trimmed[7..].trim()
    } else {
        trimmed
    }
}

fn extract_claim_i64(payload: &Value, key: &str) -> Option<i64> {
    let v = payload.get(key)?;
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
}

fn sign_hmac_bytes(alg: JwtAlgorithm, key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    match alg {
        JwtAlgorithm::Hs256 => {
            let mut mac = HmacSha256::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA256 key error: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        JwtAlgorithm::Hs384 => {
            let mut mac = HmacSha384::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA384 key error: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        JwtAlgorithm::Hs512 => {
            let mut mac = HmacSha512::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA512 key error: {e}"))?;
            mac.update(data);
            Ok(mac.finalize().into_bytes().to_vec())
        }
        JwtAlgorithm::None => Ok(Vec::new()),
    }
}

fn verify_hmac_bytes(
    alg: JwtAlgorithm,
    key: &[u8],
    data: &[u8],
    signature: &[u8],
) -> Result<bool, String> {
    match alg {
        JwtAlgorithm::Hs256 => {
            let mut mac = HmacSha256::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA256 key error: {e}"))?;
            mac.update(data);
            Ok(mac.verify_slice(signature).is_ok())
        }
        JwtAlgorithm::Hs384 => {
            let mut mac = HmacSha384::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA384 key error: {e}"))?;
            mac.update(data);
            Ok(mac.verify_slice(signature).is_ok())
        }
        JwtAlgorithm::Hs512 => {
            let mut mac = HmacSha512::new_from_slice(key)
                .map_err(|e| format!("HMAC-SHA512 key error: {e}"))?;
            mac.update(data);
            Ok(mac.verify_slice(signature).is_ok())
        }
        JwtAlgorithm::None => Ok(false),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// JSON pretty / minify / escape / unescape
// ─────────────────────────────────────────────────────────────────────────────

/// Pretty-prints any valid JSON document with 2-space indentation.
pub fn json_pretty(input: &str) -> Result<String, String> {
    let val: Value = serde_json::from_str(input).map_err(|e| format!("Invalid JSON: {e}"))?;
    serde_json::to_string_pretty(&val).map_err(|e| format!("JSON format error: {e}"))
}

/// Minifies any valid JSON document into compact single-line JSON.
pub fn json_minify(input: &str) -> Result<String, String> {
    let val: Value = serde_json::from_str(input).map_err(|e| format!("Invalid JSON: {e}"))?;
    serde_json::to_string(&val).map_err(|e| format!("JSON minify error: {e}"))
}

/// Escapes raw text into a JSON string literal (quoted).
pub fn json_escape_string(input: &str) -> String {
    serde_json::to_string(input).unwrap_or_else(|_| format!("\"{input}\""))
}

/// Unescapes a JSON string literal (accepts both quoted `"a\nb"` and bare `a\nb`).
pub fn json_unescape_string(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        serde_json::from_str::<String>(trimmed)
            .map_err(|e| format!("Invalid escaped JSON string: {e}"))
    } else {
        let wrapped = format!("\"{trimmed}\"");
        serde_json::from_str::<String>(&wrapped)
            .map_err(|e| format!("Invalid escaped JSON string: {e}"))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Timestamp conversions (Unix s / ms ↔ ISO-8601 UTC)
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimestampInfo {
    pub unix_seconds: i64,
    pub unix_millis: i64,
    pub iso_utc: String,
}

/// Returns the current system UTC timestamp.
pub fn now_timestamp() -> TimestampInfo {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default();
    timestamp_from_unix(millis, true)
}

/// Converts a Unix timestamp in seconds (`is_millis = false`) or milliseconds (`is_millis = true`).
pub fn timestamp_from_unix(value: i64, is_millis: bool) -> TimestampInfo {
    let (unix_seconds, unix_millis) = if is_millis {
        (value.div_euclid(1000), value)
    } else {
        (value, value.saturating_mul(1000))
    };
    let iso_utc = format_unix_millis_iso_utc(unix_millis);
    TimestampInfo {
        unix_seconds,
        unix_millis,
        iso_utc,
    }
}

/// Parses either a Unix timestamp (seconds or milliseconds) or an ISO-8601 UTC / offset datetime.
pub fn parse_timestamp_input(input: &str) -> Result<TimestampInfo, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Timestamp input is empty".to_owned());
    }
    if let Ok(num) = trimmed.parse::<i64>() {
        let is_millis = num.unsigned_abs() >= 100_000_000_000;
        return Ok(timestamp_from_unix(num, is_millis));
    }
    let millis = parse_iso8601_to_millis(trimmed)?;
    Ok(timestamp_from_unix(millis, true))
}

/// Formats Unix seconds as an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_unix_iso_utc(unix_secs: i64) -> String {
    let (y, m, d, hour, minute, second) = civil_from_unix_secs(unix_secs);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Formats Unix milliseconds as an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SS.sssZ`).
pub fn format_unix_millis_iso_utc(unix_millis: i64) -> String {
    let secs = unix_millis.div_euclid(1000);
    let millis = unix_millis.rem_euclid(1000);
    let (y, m, d, hour, minute, second) = civil_from_unix_secs(secs);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

fn current_unix_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or_default()
}

fn civil_from_unix_secs(secs: i64) -> (i64, u64, u64, i64, i64, i64) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y, m, d, hour, minute, second)
}

/// Howard Hinnant's `days_from_civil` algorithm (UTC epoch 1970-01-01 = 0).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn parse_iso8601_to_millis(input: &str) -> Result<i64, String> {
    let s = input.trim();
    let (date_part, time_and_tz) = if let Some(pair) = s.split_once('T') {
        (pair.0, Some(pair.1))
    } else if let Some(pair) = s.split_once('t') {
        (pair.0, Some(pair.1))
    } else if let Some(pair) = s.split_once(' ') {
        (pair.0, Some(pair.1))
    } else {
        (s, None)
    };

    let mut date_it = date_part.split('-');
    let year: i64 = date_it
        .next()
        .ok_or_else(|| "Missing year in ISO-8601 date".to_owned())?
        .parse()
        .map_err(|_| "Invalid year in ISO-8601 date".to_owned())?;
    let month: u32 = date_it
        .next()
        .ok_or_else(|| "Missing month in ISO-8601 date".to_owned())?
        .parse()
        .map_err(|_| "Invalid month in ISO-8601 date".to_owned())?;
    let day: u32 = date_it
        .next()
        .ok_or_else(|| "Missing day in ISO-8601 date".to_owned())?
        .parse()
        .map_err(|_| "Invalid day in ISO-8601 date".to_owned())?;
    if date_it.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err("Invalid calendar date in ISO-8601 string".to_owned());
    }

    let (hour, minute, second, millis, offset_secs) = if let Some(rest) = time_and_tz {
        let rest = rest.trim();
        let (time_body, offset_secs) = if let Some(stripped) = rest.strip_suffix(['Z', 'z']) {
            (stripped, 0i64)
        } else if let Some(pos) = rest.rfind(['+', '-']) {
            let tz = &rest[pos..];
            let off = parse_tz_offset_secs(tz)?;
            (&rest[..pos], off)
        } else {
            (rest, 0i64)
        };

        let (hms, frac_ms) = if let Some((left, frac)) = time_body.split_once('.') {
            let digits: String = frac.chars().take_while(char::is_ascii_digit).collect();
            let ms = match digits.len() {
                0 => 0i64,
                1 => digits.parse::<i64>().unwrap_or(0) * 100,
                2 => digits.parse::<i64>().unwrap_or(0) * 10,
                _ => digits[..3].parse::<i64>().unwrap_or(0),
            };
            (left, ms)
        } else {
            (time_body, 0i64)
        };

        let mut hms_it = hms.split(':');
        let h: i64 = hms_it
            .next()
            .ok_or_else(|| "Missing hour in ISO-8601 time".to_owned())?
            .parse()
            .map_err(|_| "Invalid hour in ISO-8601 time".to_owned())?;
        let m: i64 = hms_it
            .next()
            .ok_or_else(|| "Missing minute in ISO-8601 time".to_owned())?
            .parse()
            .map_err(|_| "Invalid minute in ISO-8601 time".to_owned())?;
        let sec: i64 = match hms_it.next() {
            Some(v) => v
                .parse()
                .map_err(|_| "Invalid second in ISO-8601 time".to_owned())?,
            None => 0,
        };
        if hms_it.next().is_some()
            || !(0..=23).contains(&h)
            || !(0..=59).contains(&m)
            || !(0..=59).contains(&sec)
        {
            return Err("Time component out of range in ISO-8601 string".to_owned());
        }
        (h, m, sec, frac_ms, offset_secs)
    } else {
        (0, 0, 0, 0, 0)
    };

    let days = days_from_civil(year, month, day);
    let secs = days
        .checked_mul(86_400)
        .and_then(|s| s.checked_add(hour * 3600 + minute * 60 + second - offset_secs))
        .ok_or_else(|| "Timestamp overflow".to_owned())?;
    secs.checked_mul(1000)
        .and_then(|ms| ms.checked_add(millis))
        .ok_or_else(|| "Timestamp millisecond overflow".to_owned())
}

fn parse_tz_offset_secs(tz: &str) -> Result<i64, String> {
    let (sign, body) = if let Some(rest) = tz.strip_prefix('+') {
        (1i64, rest)
    } else if let Some(rest) = tz.strip_prefix('-') {
        (-1i64, rest)
    } else {
        return Err(format!("Invalid timezone offset `{tz}`"));
    };
    let (h_str, m_str) = if let Some(pair) = body.split_once(':') {
        pair
    } else if body.len() == 4 {
        (&body[..2], &body[2..])
    } else if body.len() == 2 {
        (body, "00")
    } else {
        return Err(format!("Invalid timezone offset `{tz}`"));
    };
    let h: i64 = h_str
        .parse()
        .map_err(|_| format!("Invalid timezone hours `{tz}`"))?;
    let m: i64 = m_str
        .parse()
        .map_err(|_| format!("Invalid timezone minutes `{tz}`"))?;
    if !(0..=23).contains(&h) || !(0..=59).contains(&m) {
        return Err(format!("Timezone offset out of range `{tz}`"));
    }
    Ok(sign * (h * 3600 + m * 60))
}

// ─────────────────────────────────────────────────────────────────────────────
// Cryptographic Hash & HMAC utilities
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HashDigest {
    pub hex: String,
    pub base64: String,
}

fn digest_from_bytes(bytes: &[u8]) -> HashDigest {
    HashDigest {
        hex: hex::encode(bytes),
        base64: STANDARD.encode(bytes),
    }
}

pub fn sha256_digest(input: &[u8]) -> HashDigest {
    let mut hasher = Sha256::new();
    hasher.update(input);
    digest_from_bytes(&hasher.finalize())
}

pub fn sha512_digest(input: &[u8]) -> HashDigest {
    let mut hasher = Sha512::new();
    hasher.update(input);
    digest_from_bytes(&hasher.finalize())
}

pub fn hmac_sha256_digest(key: &[u8], input: &[u8]) -> HashDigest {
    match HmacSha256::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(input);
            digest_from_bytes(&mac.finalize().into_bytes())
        }
        Err(_) => HashDigest::default(),
    }
}

pub fn hmac_sha512_digest(key: &[u8], input: &[u8]) -> HashDigest {
    match HmacSha512::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(input);
            digest_from_bytes(&mac.finalize().into_bytes())
        }
        Err(_) => HashDigest::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_decode_and_query_parsing() {
        assert_eq!(
            url_encode_component("hello world/a?b=1&c=你好"),
            "hello%20world%2Fa%3Fb%3D1%26c%3D%E4%BD%A0%E5%A5%BD"
        );
        assert_eq!(
            url_decode("hello%20world%2Fa%3Fb%3D1%26c%3D%E4%BD%A0%E5%A5%BD")
                .ok()
                .as_deref(),
            Some("hello world/a?b=1&c=你好")
        );
        assert_eq!(
            url_encode_uri("https://api.example.com/search?q=hello world&lang=zh"),
            "https://api.example.com/search?q=hello%20world&lang=zh"
        );

        let params = parse_query_params(
            "https://api.example.com/v1/items?q=hello+world&tag=%E4%B8%AD%E6%96%87&empty=#top",
        );
        assert_eq!(
            params,
            vec![
                QueryParam {
                    key: "q".into(),
                    value: "hello world".into(),
                },
                QueryParam {
                    key: "tag".into(),
                    value: "中文".into(),
                },
                QueryParam {
                    key: "empty".into(),
                    value: String::new(),
                },
            ]
        );
    }

    #[test]
    fn base64_standard_and_url_safe_round_trip() {
        let sample = "Vela Proxy 🚀 +/?=";
        let std_enc = base64_encode(sample, false);
        assert_eq!(base64_decode(&std_enc, false).ok().as_deref(), Some(sample));
        let url_enc = base64_encode(sample, true);
        assert!(!url_enc.contains('='));
        assert!(!url_enc.contains('+'));
        assert!(!url_enc.contains('/'));
        assert_eq!(base64_decode(&url_enc, true).ok().as_deref(), Some(sample));
    }

    #[test]
    fn jwt_encode_decode_and_verify_all_algorithms() {
        let header = r#"{"alg":"HS256","typ":"JWT"}"#;
        let payload = r#"{"sub":"u_42","role":"admin","iat":1700000000,"exp":1900000000}"#;

        for alg in [
            JwtAlgorithm::Hs256,
            JwtAlgorithm::Hs384,
            JwtAlgorithm::Hs512,
        ] {
            let token = encode_jwt(header, payload, "super-secret", alg);
            assert!(token.is_ok(), "encode failed for {alg:?}");
            let token = token.unwrap_or_default();

            let decoded = decode_jwt_at(&format!("Bearer {token}"), 1_800_000_000);
            assert!(decoded.is_ok());
            let decoded = decoded.unwrap_or_default();
            assert_eq!(decoded.algorithm, alg.as_str());
            assert_eq!(decoded.issued_at, Some(1_700_000_000));
            assert_eq!(decoded.expires_at, Some(1_900_000_000));
            assert_eq!(decoded.is_expired, Some(false));

            assert_eq!(verify_jwt_hmac(&token, "super-secret"), Ok(true));
            assert_eq!(verify_jwt_hmac(&token, "wrong-secret"), Ok(false));
        }

        let unsigned = encode_jwt(header, payload, "", JwtAlgorithm::None).unwrap_or_default();
        assert!(unsigned.ends_with('.'));
        let decoded_expired = decode_jwt_at(&unsigned, 2_000_000_000).unwrap_or_default();
        assert_eq!(decoded_expired.algorithm, "none");
        assert_eq!(decoded_expired.is_expired, Some(true));
        assert!(verify_jwt_hmac(&unsigned, "any").is_err());
    }

    #[test]
    fn json_format_minify_escape_unescape() {
        let raw = r#"{"b":1,"a":[true,"hi"]}"#;
        let pretty = json_pretty(raw).unwrap_or_default();
        assert!(pretty.contains('\n'));
        let minified = json_minify(&pretty).unwrap_or_default();
        assert!(!minified.contains('\n'));
        assert!(!minified.contains(' '));
        assert_eq!(
            serde_json::from_str::<Value>(&minified).ok(),
            serde_json::from_str::<Value>(raw).ok()
        );

        let escaped = json_escape_string("line1\n\"quoted\"");
        assert_eq!(escaped, r#""line1\n\"quoted\"""#);
        assert_eq!(
            json_unescape_string(&escaped).ok().as_deref(),
            Some("line1\n\"quoted\"")
        );
        assert_eq!(
            json_unescape_string(r#"line1\n\"quoted\""#).ok().as_deref(),
            Some("line1\n\"quoted\"")
        );
    }

    #[test]
    fn timestamp_round_trips_unix_and_iso8601() {
        let info = parse_timestamp_input("1700000000").unwrap_or_default();
        assert_eq!(info.unix_seconds, 1_700_000_000);
        assert_eq!(info.unix_millis, 1_700_000_000_000);
        assert_eq!(info.iso_utc, "2023-11-14T22:13:20.000Z");

        let from_iso = parse_timestamp_input("2023-11-14T22:13:20.123Z").unwrap_or_default();
        assert_eq!(from_iso.unix_millis, 1_700_000_000_123);
        assert_eq!(from_iso.iso_utc, "2023-11-14T22:13:20.123Z");

        let from_offset = parse_timestamp_input("2023-11-15T06:13:20+08:00").unwrap_or_default();
        assert_eq!(from_offset.unix_seconds, 1_700_000_000);
    }

    #[test]
    fn hashes_and_hmac_match_standard_vectors() {
        // SHA-256("abc") NIST vector
        let sha256 = sha256_digest(b"abc");
        assert_eq!(
            sha256.hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(!sha256.base64.is_empty());

        // SHA-512("abc") NIST vector
        let sha512 = sha512_digest(b"abc");
        assert_eq!(
            sha512.hex,
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );

        // RFC 4231 Test Case 2: HMAC-SHA256("Jefe", "what do ya want for nothing?")
        let hmac256 = hmac_sha256_digest(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hmac256.hex,
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
