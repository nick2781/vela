//! Native stdio Model Context Protocol (MCP) server (`vela mcp`).
//!
//! Speaks JSON-RPC 2.0 over newline-delimited stdin/stdout (`protocolVersion: "2024-11-05"`)
//! and forwards tool calls to the running Vela desktop runtime over its local Unix domain
//! control socket (`vela-ctl.sock`). Never writes logs or non-JSON-RPC output to stdout.

use anyhow::Result;
use serde_json::{Value, json};
use std::io::{BufRead as _, Write as _};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use vela_runtime::ipc::send_ipc_request;

pub const PROTOCOL_VERSION: &str = "2024-11-05";
const SERVER_NAME: &str = "vela";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_RULE_TTL: &str = "15m";

const JSONRPC_PARSE_ERROR: i64 = -32700;
const JSONRPC_INVALID_REQUEST: i64 = -32600;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;

enum ToolOutcome {
    Ok(Value),
    ToolError(String),
    InvalidParams(String),
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn jsonrpc_err(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        },
    })
}

fn tool_result_ok(data: &Value) -> Value {
    let text = serde_json::to_string_pretty(data).unwrap_or_else(|_| data.to_string());
    json!({
        "content": [
            {
                "type": "text",
                "text": text,
            }
        ],
        "isError": false,
    })
}

fn tool_result_err(message: impl Into<String>) -> Value {
    json!({
        "content": [
            {
                "type": "text",
                "text": message.into(),
            }
        ],
        "isError": true,
    })
}

pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "vela_status",
            "description": "Return Vela runtime status, active routing mode, proxy/TUN state, listening ports, active connection count, and capture state.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_capture_list",
            "description": "List captured HTTP/HTTPS/gRPC/SSE/WebSocket exchanges with optional host, method, status, protocol, body_query, and limit filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "host": {
                        "type": "string",
                        "description": "Case-insensitive host or URL substring filter."
                    },
                    "method": {
                        "type": "string",
                        "description": "HTTP method filter (e.g. GET, POST, PUT, DELETE)."
                    },
                    "status": {
                        "type": "string",
                        "description": "Exact status code (e.g. '500') or status class ('2xx', '4xx', '5xx')."
                    },
                    "protocol": {
                        "type": "string",
                        "description": "Protocol filter: grpc, protobuf, sse, ws, or graphql."
                    },
                    "body_query": {
                        "type": "string",
                        "description": "Case-insensitive substring or /regex/ search across request_body, response_body, and decoded bodies."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of captured exchanges to return (1-500, default 50).",
                        "minimum": 1,
                        "maximum": 500
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_capture_inspect",
            "description": "Inspect full details for a captured exchange by ID: request/response headers, raw & formatted bodies, decoded Protobuf/plugin payloads, matched rules, and WebSocket/SSE stream frames.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "Captured exchange numeric ID."
                    }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_capture_replay",
            "description": "Replay a previously captured HTTP/HTTPS exchange by ID and return the new recorded exchange.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {
                        "type": "integer",
                        "description": "Captured exchange numeric ID to replay."
                    }
                },
                "required": ["id"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_rule_apply_ttl",
            "description": "Validate and apply an ephemeral YAML Rewrite/Mock Rule Pack in memory with an automatic expiration TTL (defaults to 15m).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "yaml": {
                        "type": "string",
                        "description": "Complete YAML Rule Pack document (version: 1, name, rules)."
                    },
                    "ttl": {
                        "type": "string",
                        "description": "Time-to-live duration such as '15m', '1h', '300s', or seconds '900' (default '15m')."
                    }
                },
                "required": ["yaml"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_rule_list",
            "description": "List all active persistent and ephemeral YAML Rule Packs loaded in Vela.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_rule_clear_ephemeral",
            "description": "Immediately remove all ephemeral agent YAML Rule Packs from Vela memory.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_proto_decode",
            "description": "Decode a base64-encoded Protobuf or gRPC binary payload using a configured message type (or schema-less wire decode when message_type is omitted).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "payload_base64": {
                        "type": "string",
                        "description": "Base64-encoded raw Protobuf or 5-byte length-prefixed gRPC frame."
                    },
                    "message_type": {
                        "type": "string",
                        "description": "Optional fully qualified Protobuf message type (e.g. 'user.v1.GetProfileResponse')."
                    }
                },
                "required": ["payload_base64"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_route_check",
            "description": "Run connectivity and egress diagnostics (exit IP & service checks, or probe a specific URL or proxy policy).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": {
                        "type": "string",
                        "description": "Optional URL to probe via both Proxy and Direct routes."
                    },
                    "proxy": {
                        "type": "string",
                        "description": "Optional policy group or proxy node name to check egress through."
                    }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_client_http",
            "description": "Send an HTTP/HTTPS request through Vela (recorded in Capture) and return status, headers, latency, and response body.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "method": {
                        "type": "string",
                        "description": "HTTP method (default 'GET', e.g. GET, POST, PUT, PATCH, DELETE)."
                    },
                    "url": {
                        "type": "string",
                        "description": "Target HTTP or HTTPS URL."
                    },
                    "headers": {
                        "type": "array",
                        "description": "Optional list of request headers in 'Name: Value' format.",
                        "items": { "type": "string" }
                    },
                    "body": {
                        "type": "string",
                        "description": "Optional request body string."
                    }
                },
                "required": ["url"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "vela_client_grpc",
            "description": "Send a native HTTP/2 gRPC unary request using loaded .proto schemas (recorded in Capture) and return status, trailers, latency, and decoded JSON response.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "endpoint": {
                        "type": "string",
                        "description": "Target gRPC endpoint URL (e.g. 'https://rpc.example.com' or 'http://127.0.0.1:50051')."
                    },
                    "service": {
                        "type": "string",
                        "description": "Fully qualified Protobuf service name (e.g. 'user.v1.UserService'). Required unless service_method is provided."
                    },
                    "method": {
                        "type": "string",
                        "description": "gRPC method name (e.g. 'GetProfile'). Required unless service_method is provided."
                    },
                    "service_method": {
                        "type": "string",
                        "description": "Combined 'package.Service/Method' target (alternative to separate service and method)."
                    },
                    "headers": {
                        "type": "array",
                        "description": "Optional gRPC metadata headers in 'Key: Value' format.",
                        "items": { "type": "string" }
                    },
                    "body_json": {
                        "type": "string",
                        "description": "JSON request message matching the .proto input type (default '{}')."
                    },
                    "timeout_ms": {
                        "type": "integer",
                        "description": "Optional request timeout in milliseconds."
                    }
                },
                "required": ["endpoint"],
                "additionalProperties": false
            }
        }),
    ]
}

fn optional_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn required_u64(args: &Value, key: &str) -> Result<u64, String> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("missing or invalid integer argument `{key}`"))
}

fn required_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("missing or empty string argument `{key}`"))
}

async fn call_tool(name: &str, args: &Value) -> ToolOutcome {
    let ipc_result = match name {
        "vela_status" => send_ipc_request("status", json!({})).await,
        "vela_capture_list" => {
            let status = args.get("status").and_then(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            });
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50);
            send_ipc_request(
                "capture.list",
                json!({
                    "host": optional_str(args, "host"),
                    "method": optional_str(args, "method"),
                    "status": status,
                    "protocol": optional_str(args, "protocol"),
                    "body_query": optional_str(args, "body_query"),
                    "limit": limit,
                }),
            )
            .await
        }
        "vela_capture_inspect" => {
            let id = match required_u64(args, "id") {
                Ok(id) => id,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            send_ipc_request("capture.show", json!({ "id": id })).await
        }
        "vela_capture_replay" => {
            let id = match required_u64(args, "id") {
                Ok(id) => id,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            send_ipc_request("capture.replay", json!({ "id": id })).await
        }
        "vela_rule_apply_ttl" => {
            let yaml = match required_str(args, "yaml") {
                Ok(yaml) => yaml,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            let ttl_secs = match args.get("ttl") {
                None | Some(Value::Null) => match crate::parse_duration_secs(DEFAULT_RULE_TTL) {
                    Ok(secs) => secs,
                    Err(err) => return ToolOutcome::InvalidParams(err.to_string()),
                },
                Some(Value::Number(n)) => match n.as_u64() {
                    Some(secs) => secs,
                    None => {
                        return ToolOutcome::InvalidParams(
                            "ttl must be a positive duration string or integer seconds".into(),
                        );
                    }
                },
                Some(Value::String(raw)) => match crate::parse_duration_secs(raw) {
                    Ok(secs) => secs,
                    Err(err) => return ToolOutcome::InvalidParams(err.to_string()),
                },
                Some(_) => {
                    return ToolOutcome::InvalidParams(
                        "ttl must be a duration string (e.g. '15m') or integer seconds".into(),
                    );
                }
            };
            if let Err(err) = send_ipc_request("rules.validate", json!({ "yaml": &yaml })).await {
                return ToolOutcome::ToolError(err.to_string());
            }
            send_ipc_request(
                "rules.apply",
                json!({
                    "yaml": yaml,
                    "ephemeral": true,
                    "ttl_secs": ttl_secs,
                }),
            )
            .await
        }
        "vela_rule_list" => send_ipc_request("rules.list", json!({})).await,
        "vela_rule_clear_ephemeral" => send_ipc_request("rules.clear_ephemeral", json!({})).await,
        "vela_proto_decode" => {
            let payload_base64 = match required_str(args, "payload_base64") {
                Ok(payload) => payload,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            let message_type = optional_str(args, "message_type");
            send_ipc_request(
                "plugin.protobuf.decode",
                json!({
                    "message_type": message_type,
                    "payload_base64": payload_base64,
                }),
            )
            .await
        }
        "vela_route_check" => {
            let url = optional_str(args, "url");
            let proxy = optional_str(args, "proxy");
            send_ipc_request("check", json!({ "url": url, "proxy": proxy })).await
        }
        "vela_client_http" => {
            let url = match required_str(args, "url") {
                Ok(url) => url,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            let method = optional_str(args, "method").unwrap_or_else(|| "GET".into());
            let headers = args
                .get("headers")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let body = args
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            send_ipc_request(
                "client.http",
                json!({
                    "method": method.to_ascii_uppercase(),
                    "url": url,
                    "headers": headers,
                    "body": body,
                }),
            )
            .await
        }
        "vela_client_grpc" => {
            let endpoint = match required_str(args, "endpoint") {
                Ok(ep) => ep,
                Err(msg) => return ToolOutcome::InvalidParams(msg),
            };
            let (service, method) = if let Some(combined) = optional_str(args, "service_method") {
                let trimmed = combined.trim_start_matches('/');
                let Some((svc, meth)) = trimmed.split_once('/') else {
                    return ToolOutcome::InvalidParams(format!(
                        "invalid `service_method` `{combined}` (expected `package.Service/Method`)"
                    ));
                };
                (svc.trim().to_owned(), meth.trim().to_owned())
            } else {
                let svc = match required_str(args, "service") {
                    Ok(s) => s,
                    Err(msg) => return ToolOutcome::InvalidParams(msg),
                };
                let meth = match required_str(args, "method") {
                    Ok(m) => m,
                    Err(msg) => return ToolOutcome::InvalidParams(msg),
                };
                (svc, meth)
            };
            if service.is_empty() || method.is_empty() {
                return ToolOutcome::InvalidParams(
                    "both gRPC `service` and `method` must be non-empty".into(),
                );
            }
            let headers = args
                .get("headers")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let body_json = args
                .get("body_json")
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_owned();
            let timeout_ms = args.get("timeout_ms").and_then(Value::as_u64);
            send_ipc_request(
                "client.grpc",
                json!({
                    "endpoint": endpoint,
                    "service": service,
                    "method": method,
                    "headers": headers,
                    "body_json": body_json,
                    "timeout_ms": timeout_ms,
                }),
            )
            .await
        }
        unknown => return ToolOutcome::InvalidParams(format!("Unknown tool: {unknown}")),
    };

    match ipc_result {
        Ok(data) => ToolOutcome::Ok(data),
        Err(err) => ToolOutcome::ToolError(err.to_string()),
    }
}

pub async fn handle_message(raw_line: &str) -> Option<Value> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() {
        return None;
    }

    let msg: Value = match serde_json::from_str(trimmed) {
        Ok(val) => val,
        Err(err) => {
            return Some(jsonrpc_err(
                Value::Null,
                JSONRPC_PARSE_ERROR,
                format!("Parse error: {err}"),
            ));
        }
    };

    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_err(
            Value::Null,
            JSONRPC_INVALID_REQUEST,
            "Invalid Request: expected JSON object",
        ));
    };

    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|req_id| {
            jsonrpc_err(
                req_id,
                JSONRPC_INVALID_REQUEST,
                "Invalid Request: missing string method",
            )
        });
    };

    // Notifications (no `id`) must never receive a JSON-RPC response.
    if method == "notifications/initialized" || method.starts_with("notifications/") {
        return None;
    }

    let req_id = id?;
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    let response = match method {
        "initialize" => jsonrpc_ok(
            req_id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION,
                }
            }),
        ),
        "ping" => jsonrpc_ok(req_id, json!({})),
        "tools/list" => jsonrpc_ok(req_id, json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let Some(tool_name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_err(
                    req_id,
                    JSONRPC_INVALID_PARAMS,
                    "Invalid params: missing tool `name`",
                ));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(jsonrpc_err(
                    req_id,
                    JSONRPC_INVALID_PARAMS,
                    "Invalid params: `arguments` must be an object",
                ));
            }
            match call_tool(tool_name, &args).await {
                ToolOutcome::Ok(data) => jsonrpc_ok(req_id, tool_result_ok(&data)),
                ToolOutcome::ToolError(msg) => jsonrpc_ok(req_id, tool_result_err(msg)),
                ToolOutcome::InvalidParams(msg) => jsonrpc_err(req_id, JSONRPC_INVALID_PARAMS, msg),
            }
        }
        other => jsonrpc_err(
            req_id,
            JSONRPC_METHOD_NOT_FOUND,
            format!("Method not found: {other}"),
        ),
    };

    Some(response)
}

/// Serves MCP JSON-RPC 2.0 over any newline-delimited async reader/writer pair.
pub async fn serve_stream<R, W>(mut reader: R, mut writer: W) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).await?;
        if read == 0 {
            break;
        }
        if let Some(resp) = handle_message(&line).await {
            let mut encoded = serde_json::to_string(&resp)?;
            encoded.push('\n');
            writer.write_all(encoded.as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

/// Runs the native MCP stdio server until stdin reaches EOF.
pub async fn serve_stdio() -> Result<()> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<std::io::Result<String>>(32);
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let mut locked = stdin.lock();
        let mut buf = String::new();
        loop {
            buf.clear();
            match locked.read_line(&mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.blocking_send(Ok(std::mem::take(&mut buf))).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.blocking_send(Err(err));
                    break;
                }
            }
        }
    });

    while let Some(next_line) = rx.recv().await {
        let line = next_line?;
        if let Some(resp) = handle_message(&line).await {
            let mut encoded = serde_json::to_string(&resp)?;
            encoded.push('\n');
            let stdout = std::io::stdout();
            let mut locked = stdout.lock();
            locked.write_all(encoded.as_bytes())?;
            locked.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[tokio::test]
    async fn mcp_stream_handles_handshake_ping_tools_list_and_errors() -> Result<()> {
        let (client_io, server_io) = tokio::io::duplex(16 * 1024);
        let (server_read, server_write) = tokio::io::split(server_io);
        let server_task =
            tokio::spawn(
                async move { serve_stream(BufReader::new(server_read), server_write).await },
            );

        let (client_read, mut client_write) = tokio::io::split(client_io);
        let mut lines = BufReader::new(client_read).lines();

        // 1. initialize
        client_write
            .write_all(
                br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"0.1"}}}
"#,
            )
            .await?;
        let init_line = lines.next_line().await?.unwrap_or_default();
        let init_resp: Value = serde_json::from_str(&init_line)?;
        assert_eq!(init_resp["id"], json!(1));
        assert_eq!(init_resp["result"]["protocolVersion"], json!("2024-11-05"));
        assert_eq!(init_resp["result"]["serverInfo"]["name"], json!("vela"));

        // 2. notifications/initialized (must not emit a response) + ping
        client_write
            .write_all(
                br#"{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"ping"}
"#,
            )
            .await?;
        let ping_line = lines.next_line().await?.unwrap_or_default();
        let ping_resp: Value = serde_json::from_str(&ping_line)?;
        assert_eq!(ping_resp["id"], json!(2));
        assert_eq!(ping_resp["result"], json!({}));

        // 3. tools/list
        client_write
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\"}\n")
            .await?;
        let tools_line = lines.next_line().await?.unwrap_or_default();
        let tools_resp: Value = serde_json::from_str(&tools_line)?;
        let tools = tools_resp["result"]["tools"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("missing tools array"))?;
        assert_eq!(tools.len(), 11);

        // 4. unknown tool -> -32602
        client_write
            .write_all(
                br#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"no_such_tool","arguments":{}}}
"#,
            )
            .await?;
        let err_line = lines.next_line().await?.unwrap_or_default();
        let err_resp: Value = serde_json::from_str(&err_line)?;
        assert_eq!(err_resp["id"], json!(4));
        assert_eq!(err_resp["error"]["code"], json!(JSONRPC_INVALID_PARAMS));

        // 5. parse error -> -32700
        client_write.write_all(b"{not valid json\n").await?;
        let parse_line = lines.next_line().await?.unwrap_or_default();
        let parse_resp: Value = serde_json::from_str(&parse_line)?;
        assert_eq!(parse_resp["error"]["code"], json!(JSONRPC_PARSE_ERROR));

        client_write.shutdown().await?;
        drop(client_write);
        drop(lines);
        server_task.await??;
        Ok(())
    }
}
