# Official Vela Plugins

Zero-dependency Python 3 JSON-RPC 2.0 external plugins ready to install into Vela.

| Plugin | ID | Content Types | Purpose |
| --- | --- | --- | --- |
| [`llm-sse-decoder`](./llm-sse-decoder/) | `ext.llm-sse-decoder` | `text/event-stream` | Aggregates OpenAI, Anthropic, and Gemini SSE deltas into structured transcripts (`provider`, `model`, `assistant_text`, `tool_calls`, `usage`, `chunk_count`). |
| [`jwt-inspector`](./jwt-inspector/) | `ext.jwt-inspector` | `application/json`, `text/plain`, `application/jwt`, `application/x-www-form-urlencoded` | Detects JWTs in JSON, text, or `Bearer` payloads and decodes headers, claims, UTC `exp`/`iat` timestamps, and expiration status without verifying signatures. |
| [`graphql-inspector`](./graphql-inspector/) | `ext.graphql-inspector` | `application/json`, `application/graphql` | Detects GraphQL JSON request bodies and extracts `operation`, `type`, root `fields`, `variables`, and formatted `query`. |

## Install with `vela plugin install`

```bash
vela plugin install ./plugins/llm-sse-decoder --link
vela plugin install ./plugins/jwt-inspector --link
vela plugin install ./plugins/graphql-inspector --link
vela plugin list --json
```

## Run Automated Verification Tests

```bash
python3 plugins/test_plugins.py
```
