# JWT Token Inspector (`ext.jwt-inspector`)

> **SDK Reference Example**: Vela now includes a zero-dependency **Built-in Rust** **JWT Inspector** (`vela.decoder.jwt`) that automatically unlocks the `JWT` tab in Capture (and pairs with `vela.tools.codec` for signature verification and signing). This directory is kept as a standalone **Python 3 External JSON-RPC SDK Example**.

Zero-dependency Python 3 JSON-RPC external plugin example for Vela that detects JSON Web Tokens (JWTs) in JSON, plain text, `Bearer ...`, or form-encoded payloads and decodes their header, claims, human-readable UTC timestamps, and expiration status.

> **Security Note**: This plugin inspects JWT structure and timestamps for debugging only — it **does not** verify cryptographic signatures (`signature_verified: false`).

## Output Fields

When one or more JWTs are detected in the payload, `decode_payload` returns:

- `token_count`: Total number of valid JWTs found
- `signature_verified`: Always `false`
- `header` / `claims` / `timestamps` / `expired` / `status`: Convenience summary for the first detected token
- `tokens`: Full array of decoded tokens with `source` (e.g., `$.access_token`, `bearer`, `raw`), `header`, `claims`, ISO-8601 UTC `timestamps` (`iat`, `exp`, `nbf`, `auth_time`), `expired`, `status` (`"valid"`, `"expired"`, `"not_yet_valid"`, or `"no_expiration"`), and `seconds_until_expiry`

Payloads without valid JWTs return `null`.

## Install & Test

```bash
vela plugin install ./plugins/jwt-inspector --link
vela plugin list --json
```

Quick manual JSON-RPC check:

```bash
python3 plugins/jwt-inspector/main.py <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"describe","params":{}}
JSON
```
