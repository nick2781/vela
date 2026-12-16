#!/usr/bin/env node
/**
 * Vela External Plugin SDK Example (Node.js, zero dependencies).
 *
 * Demonstrates all three JSON-RPC 2.0 hooks over stdin/stdout:
 * - decode_payload: parses `application/x-vela-kv` (`key=value;...`) frames
 * - rewrite_request: tags outgoing requests with diagnostic headers
 * - rewrite_response: tags responses and strips `X-Powered-By`
 *
 * Important: never write logs to stdout; stdout is reserved strictly for the
 * single-line JSON-RPC 2.0 response. Send diagnostics to process.stderr.
 */

import fs from "node:fs";

const METADATA = {
  id: "ext.header-tagger-node",
  name: "Header Tagger & KV Decoder (Node.js)",
  version: "1.3.0",
  runtime: "node",
  description:
    "Zero-dependency Node.js external JSON-RPC plugin example demonstrating decode_payload, rewrite_request, and rewrite_response hooks.",
  hooks: ["decode_payload", "rewrite_request", "rewrite_response"],
  content_types: ["application/x-vela-kv"],
};

function hasHeaderIgnoreCase(headers, targetKey) {
  if (!headers || typeof headers !== "object") return null;
  const lower = targetKey.toLowerCase();
  for (const [k, v] of Object.entries(headers)) {
    if (k.toLowerCase() === lower) {
      return String(v);
    }
  }
  return null;
}

function handleDecodePayload(params) {
  const contentType = String(params.content_type || "").toLowerCase();
  if (!contentType.includes("application/x-vela-kv")) {
    return null;
  }

  const rawBuf = Buffer.from(String(params.payload_base64 || ""), "base64");
  const text = rawBuf.toString("utf8").trim();
  if (!text) {
    return null;
  }

  const fields = {};
  for (const segment of text.split(";")) {
    const trimmed = segment.trim();
    const eq = trimmed.indexOf("=");
    if (eq > 0) {
      const key = trimmed.slice(0, eq).trim();
      const val = trimmed.slice(eq + 1).trim();
      if (key) fields[key] = val;
    }
  }

  const keys = Object.keys(fields);
  if (keys.length === 0) {
    return null;
  }

  return {
    protocol: "VelaKV",
    message_type: "KeyValuePayload",
    json: {
      byte_length: rawBuf.length,
      field_count: keys.length,
      fields,
    },
  };
}

function handleRewriteRequest(params) {
  if (hasHeaderIgnoreCase(params.headers, "x-vela-skip-tagger") === "1") {
    return null;
  }
  return {
    set_headers: {
      "X-Vela-SDK-Plugin": "header-tagger-node",
      "X-Vela-SDK-Runtime": "node",
    },
  };
}

function handleRewriteResponse(params) {
  if (hasHeaderIgnoreCase(params.headers, "x-vela-skip-tagger") === "1") {
    return null;
  }
  return {
    set_headers: {
      "X-Vela-Tagged-By": "ext.header-tagger-node",
    },
    del_headers: ["X-Powered-By"],
  };
}

function main() {
  const input = fs.readFileSync(0, "utf8").trim();
  if (!input) {
    return;
  }

  let req;
  try {
    req = JSON.parse(input);
  } catch (err) {
    process.stdout.write(
      JSON.stringify({
        jsonrpc: "2.0",
        id: null,
        error: { code: -32700, message: `Invalid JSON: ${err.message}` },
      }) + "\n"
    );
    return;
  }

  const id = req.id ?? 1;
  const method = req.method;
  const params = req.params && typeof req.params === "object" ? req.params : {};

  let result = null;
  if (method === "describe") {
    result = METADATA;
  } else if (method === "decode_payload") {
    result = handleDecodePayload(params);
  } else if (method === "rewrite_request") {
    result = handleRewriteRequest(params);
  } else if (method === "rewrite_response") {
    result = handleRewriteResponse(params);
  }

  process.stdout.write(
    JSON.stringify({ jsonrpc: "2.0", id, result }) + "\n"
  );
}

main();
