//! Replay assertion evaluator for `vela capture replay <id> --assert <expr>`.
//!
//! Supported assertion expressions:
//! - `status=200` or `status=2xx` (status class)
//! - `max_ms=500` (maximum response elapsed time in milliseconds)
//! - `body.contains=<text>` (checks raw and decoded response bodies)
//! - `header.<name>=<val>` (case-insensitive response header or trailer lookup)
//! - `json.<dot.path>=<expected>` (queries decoded JSON first, then raw JSON body)

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionOutcome {
    pub expr: String,
    pub passed: bool,
    pub actual: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssertionReport {
    pub passed: bool,
    pub total: usize,
    pub passed_count: usize,
    pub failed_count: usize,
    pub results: Vec<AssertionOutcome>,
}

impl AssertionReport {
    pub fn to_json(&self) -> Value {
        json!({
            "passed": self.passed,
            "total": self.total,
            "passed_count": self.passed_count,
            "failed_count": self.failed_count,
            "results": self.results.iter().map(|r| json!({
                "expr": r.expr,
                "passed": r.passed,
                "actual": r.actual,
                "message": r.message,
            })).collect::<Vec<_>>(),
        })
    }
}

pub fn evaluate_assertions(exchange: &Value, expressions: &[String]) -> AssertionReport {
    let results: Vec<AssertionOutcome> = expressions
        .iter()
        .map(|expr| evaluate_one(exchange, expr))
        .collect();
    let total = results.len();
    let passed_count = results.iter().filter(|r| r.passed).count();
    let failed_count = total.saturating_sub(passed_count);
    AssertionReport {
        passed: failed_count == 0,
        total,
        passed_count,
        failed_count,
        results,
    }
}

fn evaluate_one(exchange: &Value, raw_expr: &str) -> AssertionOutcome {
    let expr = raw_expr.trim();
    let Some((lhs_raw, rhs)) = expr.split_once('=') else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: "invalid assertion syntax (expected `key=value`)".into(),
        };
    };
    let lhs = lhs_raw.trim();

    if lhs.eq_ignore_ascii_case("status") {
        return eval_status(exchange, raw_expr, rhs.trim());
    }
    if lhs.eq_ignore_ascii_case("max_ms") {
        return eval_max_ms(exchange, raw_expr, rhs.trim());
    }
    if lhs.eq_ignore_ascii_case("body.contains") {
        return eval_body_contains(exchange, raw_expr, rhs);
    }
    if let Some(header_name) = strip_prefix_ignore_ascii_case(lhs, "header.") {
        return eval_header(exchange, raw_expr, header_name.trim(), rhs.trim());
    }
    if let Some(json_path) = strip_prefix_ignore_ascii_case(lhs, "json.") {
        return eval_json_path(exchange, raw_expr, json_path.trim(), rhs.trim());
    }

    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed: false,
        actual: None,
        message: format!(
            "unsupported assertion `{lhs}` (use status=..., max_ms=..., body.contains=..., header.<name>=..., or json.<path>=...)"
        ),
    }
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

fn eval_status(exchange: &Value, raw_expr: &str, expected: &str) -> AssertionOutcome {
    let Some(actual_code) = exchange["status"].as_u64() else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: Some("none".into()),
            message: format!("response has no HTTP status code (expected {expected})"),
        };
    };
    let lower = expected.to_ascii_lowercase();
    let passed = if let Some(prefix) = lower.strip_suffix("xx")
        && let Ok(digit) = prefix.parse::<u64>()
    {
        actual_code / 100 == digit
    } else if let Ok(exact) = lower.parse::<u64>() {
        actual_code == exact
    } else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: Some(actual_code.to_string()),
            message: format!("invalid status expectation `{expected}` (use e.g. `200` or `2xx`)"),
        };
    };
    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed,
        actual: Some(actual_code.to_string()),
        message: if passed {
            "ok".into()
        } else {
            format!("expected status {expected}, got {actual_code}")
        },
    }
}

fn eval_max_ms(exchange: &Value, raw_expr: &str, expected: &str) -> AssertionOutcome {
    let Ok(limit) = expected.parse::<u64>() else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: exchange["elapsed_ms"].as_u64().map(|v| v.to_string()),
            message: format!("invalid max_ms value `{expected}` (expected non-negative integer)"),
        };
    };
    let actual_ms = exchange["elapsed_ms"].as_u64().unwrap_or(0);
    let passed = actual_ms <= limit;
    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed,
        actual: Some(format!("{actual_ms}ms")),
        message: if passed {
            "ok".into()
        } else {
            format!("elapsed {actual_ms}ms exceeded max {limit}ms")
        },
    }
}

fn eval_body_contains(exchange: &Value, raw_expr: &str, needle: &str) -> AssertionOutcome {
    let raw_body = exchange["response_body"].as_str().unwrap_or("");
    let decoded_body = exchange["decoded_response_body"].as_str().unwrap_or("");
    let passed = raw_body.contains(needle) || decoded_body.contains(needle);
    let preview_source = if !decoded_body.is_empty() {
        decoded_body
    } else {
        raw_body
    };
    let preview: String = preview_source.chars().take(120).collect();
    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed,
        actual: Some(preview),
        message: if passed {
            "ok".into()
        } else {
            format!("response body did not contain `{needle}`")
        },
    }
}

fn eval_header(
    exchange: &Value,
    raw_expr: &str,
    header_name: &str,
    expected: &str,
) -> AssertionOutcome {
    if header_name.is_empty() {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: "missing header name in `header.<name>=<value>`".into(),
        };
    }

    let mut matched_values = Vec::new();
    for field in ["response_headers", "response_trailers"] {
        if let Some(headers) = exchange[field].as_array() {
            for h in headers {
                if let Some(name) = h["name"].as_str()
                    && name.eq_ignore_ascii_case(header_name)
                {
                    let val = h["value"].as_str().unwrap_or("").trim().to_owned();
                    matched_values.push(val);
                }
            }
        }
    }

    if matched_values.is_empty() {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: format!("response header `{header_name}` not found"),
        };
    }

    let passed = matched_values.iter().any(|v| v == expected);
    let actual_joined = matched_values.join(", ");
    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed,
        actual: Some(actual_joined.clone()),
        message: if passed {
            "ok".into()
        } else {
            format!("header `{header_name}` was `{actual_joined}`, expected `{expected}`")
        },
    }
}

fn eval_json_path(
    exchange: &Value,
    raw_expr: &str,
    path: &str,
    expected: &str,
) -> AssertionOutcome {
    if path.is_empty() {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: "missing JSON path in `json.<dot.path>=<expected>`".into(),
        };
    }

    // Prefer decoded Protobuf/plugin JSON when valid, otherwise parse raw response_body.
    let parsed_root = exchange["decoded_response_body"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .or_else(|| {
            exchange["response_body"]
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
        });

    let Some(root) = parsed_root else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: "response body is not valid JSON".into(),
        };
    };

    let Some(target) = lookup_dot_path(&root, path) else {
        return AssertionOutcome {
            expr: raw_expr.to_owned(),
            passed: false,
            actual: None,
            message: format!("JSON path `{path}` not found"),
        };
    };

    let actual_str = match target {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let passed = json_value_matches(target, expected);
    AssertionOutcome {
        expr: raw_expr.to_owned(),
        passed,
        actual: Some(actual_str.clone()),
        message: if passed {
            "ok".into()
        } else {
            format!("json.{path} was `{actual_str}`, expected `{expected}`")
        },
    }
}

fn lookup_dot_path<'a>(root: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = root;
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        match current {
            Value::Object(map) => {
                current = map.get(segment)?;
            }
            Value::Array(arr) => {
                let idx = segment.parse::<usize>().ok()?;
                current = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(current)
}

fn json_value_matches(actual: &Value, expected: &str) -> bool {
    if let Ok(expected_json) = serde_json::from_str::<Value>(expected)
        && actual == &expected_json
    {
        return true;
    }
    if let Value::String(s) = actual
        && s == expected
    {
        return true;
    }
    serde_json::to_string(actual).is_ok_and(|rendered| rendered == expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_exchange() -> Value {
        json!({
            "id": 9,
            "status": 200,
            "elapsed_ms": 42,
            "response_headers": [
                { "name": "Content-Type", "value": "application/grpc" },
                { "name": "X-Env", "value": "staging" }
            ],
            "response_trailers": [
                { "name": "grpc-status", "value": "0" }
            ],
            "response_body": "<gRPC binary · 46 bytes>",
            "decoded_response_body": r#"{"userId":"u_9842","name":"Nick","isVip":true,"quota":9999,"roles":["admin","dev"]}"#
        })
    }

    #[test]
    fn evaluates_all_supported_assertions_passing() {
        let ex = sample_exchange();
        let report = evaluate_assertions(
            &ex,
            &[
                "status=200".into(),
                "status=2xx".into(),
                "max_ms=100".into(),
                "body.contains=u_9842".into(),
                "header.x-env=staging".into(),
                "header.grpc-status=0".into(),
                "json.name=Nick".into(),
                "json.isVip=true".into(),
                "json.quota=9999".into(),
                "json.roles.0=admin".into(),
            ],
        );
        assert!(report.passed, "report: {report:?}");
        assert_eq!(report.total, 10);
        assert_eq!(report.passed_count, 10);
        assert_eq!(report.failed_count, 0);
    }

    #[test]
    fn reports_failures_for_mismatches_and_bad_syntax() {
        let ex = sample_exchange();
        let report = evaluate_assertions(
            &ex,
            &[
                "status=201".into(),
                "status=5xx".into(),
                "max_ms=10".into(),
                "body.contains=missing_token".into(),
                "header.x-env=prod".into(),
                "json.quota=500".into(),
                "json.no.such.path=1".into(),
                "bad_expr_no_equals".into(),
            ],
        );
        assert!(!report.passed);
        assert_eq!(report.total, 8);
        assert_eq!(report.passed_count, 0);
        assert_eq!(report.failed_count, 8);
    }

    #[test]
    fn falls_back_to_raw_json_body_when_no_decoded_body() {
        let ex = json!({
            "status": 201,
            "elapsed_ms": 15,
            "response_headers": [],
            "response_body": r#"{"ok":true,"nested":{"count":3}}"#
        });
        let report = evaluate_assertions(
            &ex,
            &[
                "status=2xx".into(),
                "json.ok=true".into(),
                "json.nested.count=3".into(),
            ],
        );
        assert!(report.passed, "report: {report:?}");
    }
}
