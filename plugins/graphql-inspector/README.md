# GraphQL Request Inspector (`ext.graphql-inspector`)

> **SDK Reference Example**: Vela now includes a zero-dependency **Built-in Rust** **GraphQL Inspector** (`vela.decoder.graphql`) that automatically unlocks the `GraphQL` tab in Capture with zero external runtime dependencies. This directory is kept as a standalone **Python 3 External JSON-RPC SDK Example**.

Zero-dependency Python 3 JSON-RPC external plugin example for Vela that detects GraphQL JSON request bodies (including batched requests and raw `application/graphql` documents) and extracts a clean structured summary.

## Output Fields

When a GraphQL request body is detected, `decode_payload` returns:

- `operation`: Operation name (`operationName` or named operation from the query, or `"anonymous"`)
- `type`: `"query"`, `"mutation"`, or `"subscription"`
- `fields`: Top-level selection fields requested by the operation (preserving aliases like `me: viewer` and fragment spreads)
- `variables`: Parsed GraphQL variables object (empty object `{}` when omitted)
- `query`: Cleanly formatted GraphQL query text

Non-GraphQL JSON payloads return `null` so Vela leaves them untouched.

## Install & Test

```bash
vela plugin install ./plugins/graphql-inspector --link
vela plugin list --json
```

Quick manual JSON-RPC check:

```bash
python3 plugins/graphql-inspector/main.py <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"describe","params":{}}
JSON
```
