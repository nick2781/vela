# Echo Header Rewriter (`ext.echo-rewriter-shell`)

Zero-dependency **POSIX Shell (`sh`)** External Plugin SDK example for Vela demonstrating `rewrite_request` and `rewrite_response` over stdin/stdout JSON-RPC 2.0 with no Python or Node.js required.

## Behavior

- `rewrite_request`: Adds `X-Vela-Shell-Hook: request` (returns `null` when `X-Vela-Skip-Shell: 1` is present).
- `rewrite_response`: Adds `X-Vela-Shell-Hook: response` (returns `null` when `X-Vela-Skip-Shell: 1` is present).

## Install & Test

```bash
vela plugin install ./plugins/echo-rewriter-shell --link --json
vela plugin test ext.echo-rewriter-shell --method describe --json
```

Quick manual JSON-RPC check:

```bash
sh plugins/echo-rewriter-shell/main.sh <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"rewrite_response","params":{"status":200,"headers":{}}}
JSON
```
