use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use url::Url;
use vela_domain::{
    CaptureHeader, CapturedExchange, MethodFilter, TrafficMatcher, VelaError, glob_match,
};

/// Compiled string predicate supporting glob (`*`), substring fallback, or regex (`/pat/` / `regex:pat`).
#[derive(Clone, Debug)]
pub enum TextPattern {
    Glob(String),
    Regex(Regex),
}

impl TextPattern {
    pub fn compile(raw: &str) -> Result<Self, VelaError> {
        let trimmed = raw.trim();
        if let Some(inner) = strip_regex_syntax(trimmed) {
            let re = Regex::new(inner)
                .map_err(|e| VelaError::Configuration(format!("Invalid regex `{raw}`: {e}")))?;
            Ok(Self::Regex(re))
        } else {
            Ok(Self::Glob(trimmed.to_owned()))
        }
    }

    pub fn compile_regex(raw: &str) -> Result<Self, VelaError> {
        let trimmed = raw.trim();
        let inner = strip_regex_syntax(trimmed).unwrap_or(trimmed);
        let re = Regex::new(inner)
            .map_err(|e| VelaError::Configuration(format!("Invalid regex `{raw}`: {e}")))?;
        Ok(Self::Regex(re))
    }

    pub fn is_match(&self, text: &str) -> bool {
        match self {
            Self::Regex(re) => re.is_match(text),
            Self::Glob(pat) => {
                if pat.contains('*') {
                    glob_match(pat, text)
                } else {
                    text.to_ascii_lowercase()
                        .contains(&pat.to_ascii_lowercase())
                }
            }
        }
    }
}

fn strip_regex_syntax(raw: &str) -> Option<&str> {
    if raw.len() >= 2 && raw.starts_with('/') && raw.ends_with('/') {
        return Some(&raw[1..raw.len() - 1]);
    }
    if let Some(rest) = raw.strip_prefix("regex:") {
        return Some(rest);
    }
    None
}

/// Evaluation input for `CompiledMatcher`.
#[derive(Clone, Debug)]
pub struct MatchTarget<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub host: &'a str,
    pub path: &'a str,
    pub status: Option<u16>,
    pub process: Option<&'a str>,
    pub client_ip: &'a str,
    pub headers: &'a [CaptureHeader],
    pub body: &'a str,
}

#[derive(Clone, Debug)]
pub struct CompiledMatcher {
    pub url: Option<TextPattern>,
    pub host: Option<TextPattern>,
    pub path: Option<TextPattern>,
    pub method: MethodFilter,
    pub status: Option<String>,
    pub process: Option<TextPattern>,
    pub client_ip: Option<TextPattern>,
    pub headers: Vec<(String, TextPattern)>,
    pub query: Vec<(String, TextPattern)>,
    pub body_regex: Option<TextPattern>,
    pub json_path: Option<String>,
    pub free_terms: Vec<TextPattern>,
}

impl CompiledMatcher {
    pub fn compile(raw: &TrafficMatcher) -> Result<Self, VelaError> {
        let url = compile_opt(raw.url.as_deref(), false)?;
        let host = compile_opt(raw.host.as_deref(), false)?;
        let path = compile_opt(raw.path.as_deref(), false)?;
        let process = compile_opt(raw.process.as_deref(), false)?;
        let client_ip = compile_opt(raw.client_ip.as_deref(), false)?;
        let body_regex = compile_opt(raw.body_regex.as_deref(), true)?;

        let mut headers = Vec::with_capacity(raw.headers.len());
        for (k, v) in &raw.headers {
            headers.push((k.trim().to_ascii_lowercase(), TextPattern::compile(v)?));
        }

        let mut query = Vec::with_capacity(raw.query.len());
        for (k, v) in &raw.query {
            query.push((k.trim().to_owned(), TextPattern::compile(v)?));
        }

        let status = raw
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if let Some(expr) = status.as_deref() {
            validate_status_expr(expr)?;
        }

        let json_path = raw
            .json_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        Ok(Self {
            url,
            host,
            path,
            method: raw.method.clone(),
            status,
            process,
            client_ip,
            headers,
            query,
            body_regex,
            json_path,
            free_terms: Vec::new(),
        })
    }

    /// Parses the Capture Filter Bar query into a `CompiledMatcher` so the UI filter bar
    /// and declarative YAML rules share the exact same matching semantics.
    ///
    /// Supports tokens like:
    /// `method:POST status:5xx host:api.example.com path:/v2/orders process:curl header.x-env:prod /order-\d+/`
    pub fn parse_filter_bar(raw: &str, regex_mode: bool) -> Result<Self, VelaError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Self::compile(&TrafficMatcher::default());
        }

        let mut matcher = TrafficMatcher::default();
        let mut free_terms = Vec::new();
        let mut methods = Vec::new();

        for token in split_query_tokens(trimmed) {
            if let Some((key, val)) = token.split_once(':') {
                let key_lower = key.to_ascii_lowercase();
                if val.is_empty() {
                    continue;
                }
                match key_lower.as_str() {
                    "method" | "m" => {
                        for m in val.split(',').filter(|s| !s.trim().is_empty()) {
                            methods.push(m.trim().to_ascii_uppercase());
                        }
                        continue;
                    }
                    "status" | "s" => {
                        matcher.status = Some(val.to_owned());
                        continue;
                    }
                    "host" | "h" => {
                        matcher.host = Some(val.to_owned());
                        continue;
                    }
                    "path" | "p" => {
                        matcher.path = Some(val.to_owned());
                        continue;
                    }
                    "url" | "u" => {
                        matcher.url = Some(val.to_owned());
                        continue;
                    }
                    "process" | "app" | "src" => {
                        matcher.process = Some(val.to_owned());
                        continue;
                    }
                    "ip" | "client" => {
                        matcher.client_ip = Some(val.to_owned());
                        continue;
                    }
                    "body" | "b" => {
                        matcher.body_regex = Some(val.to_owned());
                        continue;
                    }
                    "json" | "jq" => {
                        matcher.json_path = Some(val.to_owned());
                        continue;
                    }
                    _ if key_lower.starts_with("header.") => {
                        let name = key_lower.trim_start_matches("header.").to_owned();
                        if !name.is_empty() {
                            matcher.headers.insert(name, val.to_owned());
                            continue;
                        }
                    }
                    _ if key_lower.starts_with("query.") => {
                        let name = key.split_once('.').map(|(_, r)| r).unwrap_or("").to_owned();
                        if !name.is_empty() {
                            matcher.query.insert(name, val.to_owned());
                            continue;
                        }
                    }
                    _ => {}
                }
            }

            let pat = if regex_mode {
                TextPattern::compile_regex(&token)?
            } else {
                TextPattern::compile(&token)?
            };
            free_terms.push(pat);
        }

        if methods.len() == 1 {
            matcher.method = MethodFilter::Single(methods.remove(0));
        } else if methods.len() > 1 {
            matcher.method = MethodFilter::Many(methods);
        }

        let mut compiled = Self::compile(&matcher)?;
        compiled.free_terms = free_terms;
        Ok(compiled)
    }

    /// Converts a Filter Bar query string into a clean `TrafficMatcher` suitable for
    /// "Save Filter as YAML Rule".
    pub fn filter_bar_to_matcher(raw: &str, regex_mode: bool) -> TrafficMatcher {
        let trimmed = raw.trim();
        let mut matcher = TrafficMatcher::default();
        let mut methods = Vec::new();
        let mut free = Vec::new();

        for token in split_query_tokens(trimmed) {
            if let Some((key, val)) = token.split_once(':') {
                let key_lower = key.to_ascii_lowercase();
                if !val.is_empty() {
                    match key_lower.as_str() {
                        "method" | "m" => {
                            for m in val.split(',').filter(|s| !s.trim().is_empty()) {
                                methods.push(m.trim().to_ascii_uppercase());
                            }
                            continue;
                        }
                        "status" | "s" => {
                            matcher.status = Some(val.to_owned());
                            continue;
                        }
                        "host" | "h" => {
                            matcher.host = Some(val.to_owned());
                            continue;
                        }
                        "path" | "p" => {
                            matcher.path = Some(val.to_owned());
                            continue;
                        }
                        "url" | "u" => {
                            matcher.url = Some(val.to_owned());
                            continue;
                        }
                        "process" | "app" | "src" => {
                            matcher.process = Some(val.to_owned());
                            continue;
                        }
                        "ip" | "client" => {
                            matcher.client_ip = Some(val.to_owned());
                            continue;
                        }
                        "body" | "b" => {
                            matcher.body_regex = Some(val.to_owned());
                            continue;
                        }
                        "json" | "jq" => {
                            matcher.json_path = Some(val.to_owned());
                            continue;
                        }
                        _ if key_lower.starts_with("header.") => {
                            let name = key_lower.trim_start_matches("header.").to_owned();
                            if !name.is_empty() {
                                matcher.headers.insert(name, val.to_owned());
                                continue;
                            }
                        }
                        _ if key_lower.starts_with("query.") => {
                            let name = key.split_once('.').map(|(_, r)| r).unwrap_or("").to_owned();
                            if !name.is_empty() {
                                matcher.query.insert(name, val.to_owned());
                                continue;
                            }
                        }
                        _ => {}
                    }
                }
            }
            free.push(token);
        }

        if methods.len() == 1 {
            matcher.method = MethodFilter::Single(methods.remove(0));
        } else if methods.len() > 1 {
            matcher.method = MethodFilter::Many(methods);
        }

        if !free.is_empty() && matcher.url.is_none() {
            let joined = free.join(" ");
            matcher.url = Some(if regex_mode && strip_regex_syntax(&joined).is_none() {
                format!("/{joined}/")
            } else if joined.contains('*') || strip_regex_syntax(&joined).is_some() {
                joined
            } else {
                format!("*{joined}*")
            });
        }
        matcher
    }

    pub fn matches(&self, target: &MatchTarget<'_>) -> bool {
        if !self.method.matches(target.method) {
            return false;
        }
        if let Some(pat) = &self.url
            && !pat.is_match(target.url)
        {
            return false;
        }
        if let Some(pat) = &self.host
            && !pat.is_match(target.host)
        {
            return false;
        }
        if let Some(pat) = &self.path
            && !pat.is_match(target.path)
        {
            return false;
        }
        if let Some(expr) = self.status.as_deref() {
            let Some(code) = target.status else {
                return false;
            };
            if !match_status_expr(expr, code) {
                return false;
            }
        }
        if let Some(pat) = &self.process {
            let proc_str = target.process.unwrap_or("");
            if !pat.is_match(proc_str) {
                return false;
            }
        }
        if let Some(pat) = &self.client_ip
            && !pat.is_match(target.client_ip)
        {
            return false;
        }
        for (name, pat) in &self.headers {
            let matched = target
                .headers
                .iter()
                .any(|h| h.name.eq_ignore_ascii_case(name) && pat.is_match(&h.value));
            if !matched {
                return false;
            }
        }
        if !self.query.is_empty() {
            let parsed_query = parse_url_query(target.url);
            for (name, pat) in &self.query {
                let Some(val) = parsed_query.get(name) else {
                    return false;
                };
                if !pat.is_match(val) {
                    return false;
                }
            }
        }
        if let Some(pat) = &self.body_regex
            && !pat.is_match(target.body)
        {
            return false;
        }
        if let Some(expr) = self.json_path.as_deref()
            && !json_path_matches(target.body, expr)
        {
            return false;
        }
        for term in &self.free_terms {
            let hit = term.is_match(target.url)
                || term.is_match(target.host)
                || term.is_match(target.path)
                || term.is_match(target.method)
                || term.is_match(target.client_ip)
                || target.process.is_some_and(|p| term.is_match(p))
                || term.is_match(target.body);
            if !hit {
                return false;
            }
        }
        true
    }

    pub fn matches_exchange(&self, ex: &CapturedExchange) -> bool {
        let mut combined_headers =
            Vec::with_capacity(ex.request_headers.len() + ex.response_headers.len());
        combined_headers.extend_from_slice(&ex.request_headers);
        combined_headers.extend_from_slice(&ex.response_headers);

        let body_search = if let Some(decoded) = ex.decoded_response_body.as_deref() {
            format!("{}\n{}\n{}", ex.request_body, ex.response_body, decoded)
        } else if let Some(decoded) = ex.decoded_request_body.as_deref() {
            format!("{}\n{}\n{}", ex.request_body, decoded, ex.response_body)
        } else {
            format!("{}\n{}", ex.request_body, ex.response_body)
        };

        let target = MatchTarget {
            method: &ex.method,
            url: &ex.url,
            host: &ex.host,
            path: &ex.path,
            status: ex.status,
            process: ex.client_process.as_deref(),
            client_ip: &ex.client_ip,
            headers: &combined_headers,
            body: &body_search,
        };
        if self.matches(&target) {
            return true;
        }
        // Also allow json_path to match individually against request or response JSON/decoded JSON.
        if self.json_path.is_some() {
            for candidate_body in [
                ex.decoded_response_body.as_deref(),
                Some(ex.response_body.as_str()),
                ex.decoded_request_body.as_deref(),
                Some(ex.request_body.as_str()),
            ]
            .into_iter()
            .flatten()
            {
                let single = MatchTarget {
                    body: candidate_body,
                    ..target
                };
                if self.matches(&single) {
                    return true;
                }
            }
        }
        false
    }
}

fn compile_opt(raw: Option<&str>, force_regex: bool) -> Result<Option<TextPattern>, VelaError> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let pat = if force_regex {
        TextPattern::compile_regex(s)?
    } else {
        TextPattern::compile(s)?
    };
    Ok(Some(pat))
}

fn split_query_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut in_regex = false;

    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if in_regex {
            current.push(ch);
            if ch == '/' && (i == 0 || chars[i - 1] != '\\') {
                in_regex = false;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == '/' && current.is_empty() {
            in_regex = true;
            current.push(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
        i += 1;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub fn validate_status_expr(expr: &str) -> Result<(), VelaError> {
    for part in expr.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = part.to_ascii_lowercase();
        if lower.len() == 3 && lower.ends_with("xx") {
            let first = lower.as_bytes()[0];
            if (b'1'..=b'5').contains(&first) {
                continue;
            }
        }
        if let Some((a, b)) = lower.split_once('-')
            && a.trim().parse::<u16>().is_ok()
            && b.trim().parse::<u16>().is_ok()
        {
            continue;
        }
        if lower.parse::<u16>().is_ok() {
            continue;
        }
        return Err(VelaError::Configuration(format!(
            "Invalid status filter `{part}` (expected e.g. 200, 5xx, 400-499, or 401,403)"
        )));
    }
    Ok(())
}

pub fn match_status_expr(expr: &str, code: u16) -> bool {
    for part in expr.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let lower = part.to_ascii_lowercase();
        if lower.len() == 3 && lower.ends_with("xx") {
            let class = u16::from(lower.as_bytes()[0].saturating_sub(b'0'));
            if code / 100 == class {
                return true;
            }
        } else if let Some((a, b)) = lower.split_once('-') {
            if let (Ok(start), Ok(end)) = (a.trim().parse::<u16>(), b.trim().parse::<u16>())
                && (start..=end).contains(&code)
            {
                return true;
            }
        } else if let Ok(exact) = lower.parse::<u16>()
            && exact == code
        {
            return true;
        }
    }
    false
}

fn parse_url_query(raw_url: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Ok(parsed) = Url::parse(raw_url) {
        for (k, v) in parsed.query_pairs() {
            map.insert(k.into_owned(), v.into_owned());
        }
    } else if let Some((_, query)) = raw_url.split_once('?') {
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                map.insert(k.to_owned(), v.to_owned());
            }
        }
    }
    map
}

/// Evaluates lightweight JSON path expressions like `$.data.user.vip=true` or `$.error.code`.
pub fn json_path_matches(body: &str, expr: &str) -> bool {
    let trimmed = body.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return false;
    }
    let Ok(root) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    let (path_part, expected) = match expr.split_once('=') {
        Some((p, v)) => (p.trim(), Some(v.trim())),
        None => (expr.trim(), None),
    };
    let path_clean = path_part.trim_start_matches('$').trim_start_matches('.');
    let mut cursor = &root;
    if !path_clean.is_empty() {
        for segment in path_clean.split('.') {
            if segment.is_empty() {
                continue;
            }
            if let Some((field, idx_rest)) = segment.split_once('[') {
                if !field.is_empty() {
                    let Some(next) = cursor.get(field) else {
                        return false;
                    };
                    cursor = next;
                }
                let idx_str = idx_rest.trim_end_matches(']');
                let Ok(idx) = idx_str.parse::<usize>() else {
                    return false;
                };
                let Some(next) = cursor.get(idx) else {
                    return false;
                };
                cursor = next;
            } else {
                let Some(next) = cursor.get(segment) else {
                    return false;
                };
                cursor = next;
            }
        }
    }
    let Some(expected) = expected else {
        return !cursor.is_null();
    };
    match cursor {
        Value::String(s) => s.eq_ignore_ascii_case(expected.trim_matches('"')),
        Value::Number(n) => n.to_string() == expected,
        Value::Bool(b) => b.to_string() == expected.to_ascii_lowercase(),
        Value::Null => expected.eq_ignore_ascii_case("null"),
        other => other == expected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_and_structured_matcher_works() -> Result<(), Box<dyn std::error::Error>> {
        let mut headers = BTreeMap::new();
        headers.insert("x-env".into(), "/^(staging|canary)$/".into());
        let matcher = TrafficMatcher {
            method: MethodFilter::Many(vec!["POST".into(), "PUT".into()]),
            url: Some("/^https://api\\.example\\.com/v[12]/orders/\\d+$/".into()),
            status: Some("5xx,429".into()),
            headers,
            json_path: Some("$.data.vip=true".into()),
            ..TrafficMatcher::default()
        };
        let compiled = CompiledMatcher::compile(&matcher)?;
        let req_headers = vec![CaptureHeader {
            name: "X-Env".into(),
            value: "canary".into(),
        }];
        let target = MatchTarget {
            method: "POST",
            url: "https://api.example.com/v2/orders/9812",
            host: "api.example.com",
            path: "/v2/orders/9812",
            status: Some(502),
            process: Some("VelaApp"),
            client_ip: "127.0.0.1",
            headers: &req_headers,
            body: r#"{"data":{"vip":true}}"#,
        };
        assert!(compiled.matches(&target));

        let wrong_status = MatchTarget {
            status: Some(200),
            ..target
        };
        assert!(!compiled.matches(&wrong_status));
        Ok(())
    }

    #[test]
    fn filter_bar_query_parses_structured_and_regex() -> Result<(), Box<dyn std::error::Error>> {
        let compiled = CompiledMatcher::parse_filter_bar(
            "method:POST status:5xx host:api.example.com /orders/\\d+/",
            false,
        )?;
        let target = MatchTarget {
            method: "POST",
            url: "https://api.example.com/v2/orders/42",
            host: "api.example.com",
            path: "/v2/orders/42",
            status: Some(503),
            process: Some("curl"),
            client_ip: "127.0.0.1",
            headers: &[],
            body: "",
        };
        assert!(compiled.matches(&target));
        Ok(())
    }
}
