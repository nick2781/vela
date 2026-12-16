# Vela External Plugin SDK Examples (Multi-Language JSON-RPC 2.0)

> **Built-in Rust Plugins vs. External SDK Examples**
>
> Core capabilities — including **SSE Decoder** (`vela.decoder.sse`), **JWT Inspector** (`vela.decoder.jwt`), **GraphQL Inspector** (`vela.decoder.graphql`), **Protobuf / RPC Decoder** (`vela.decoder.protobuf`), and **Codec Toolbox** (`vela.tools.codec`) — are **Built-in Rust plugins** compiled directly into Vela with **zero Python or Node.js runtime required**.
>
> The directories below are **External JSON-RPC 2.0 Plugin SDK Examples** demonstrating how to extend Vela's live Capture & Rewrite pipeline in **any programming language** (Rust, Go, Node.js, Python, Shell, etc.).

## Included Multi-Language SDK Examples

| Example Plugin | Language | Plugin ID | Hooks | Purpose |
| --- | --- | --- | --- | --- |
| [`header-tagger-node`](./header-tagger-node/) | **Node.js** (zero-dep) | `ext.header-tagger-node` | `decode_payload`, `rewrite_request`, `rewrite_response` | Complete 3-hook example: decodes `application/x-vela-kv` key-value payloads, injects request headers, and rewrites/strips response headers. |
| [`echo-rewriter-shell`](./echo-rewriter-shell/) | **POSIX Shell (`sh`)** (zero-dep) | `ext.echo-rewriter-shell` | `rewrite_request`, `rewrite_response` | Minimal shell-only example showing live request/response header mutation with zero extra runtimes. |
| [`llm-sse-decoder`](./llm-sse-decoder/) | **Python 3** (zero-dep) | `ext.llm-sse-decoder` | `decode_payload` | Reference Python decoder aggregating OpenAI, Anthropic, and Gemini SSE deltas into structured transcripts. |
| [`jwt-inspector`](./jwt-inspector/) | **Python 3** (zero-dep) | `ext.jwt-inspector` | `decode_payload` | Reference Python decoder extracting JWT headers, claims, UTC timestamps, and expiration status. |
| [`graphql-inspector`](./graphql-inspector/) | **Python 3** (zero-dep) | `ext.graphql-inspector` | `decode_payload` | Reference Python decoder parsing GraphQL request documents, root fields, variables, and batched arrays. |

## How External Plugin Hooks Appear in Vela UI

External plugins (`ext.*`) never need to build custom UI widgets. They communicate strictly via single-line JSON-RPC 2.0 over `stdin`/`stdout`, and Vela surfaces their results in predictable, uniform **Capture** slots:

| JSON-RPC Hook | Pipeline Timing | How It Appears in Vela UI |
| --- | --- | --- |
| `decode_payload` | When a captured payload matches `content_types` | Renders your structured JSON output in the **Capture** inspector's decoded view with a `Plugin · <Name>` attribution badge. |
| `rewrite_request` | Before forwarding a captured request upstream | Mutates URL, headers, or body live and marks the exchange with a `REQ` badge + **Before / After** diff in **Capture**. |
| `rewrite_response` | After receiving an upstream response, before returning to the client | Mutates status, headers, or body live and marks the exchange with a `RES` badge + **Before / After** diff in **Capture**. |

Every installed external plugin also shows a **`Custom`** badge on its **Plugins** card alongside live telemetry (`invocations`, `last_duration_ms`, `last_stderr`/`last_error`) and automatic `mtime` hot reload.

## Scaffold a New External Plugin in Any Language

Use `vela plugin new` to generate a ready-to-run external JSON-RPC plugin in **Rust**, **Go**, **Node.js**, **Python**, or **Shell**:

```bash
# Rust (compiled binary via cargo build --release)
vela plugin new my-rust-plugin --lang rust --install --link --json

# Go (compiled binary via go build)
vela plugin new my-go-plugin --lang go --install --link --json

# Node.js (zero-dependency ESM/JS script)
vela plugin new my-node-plugin --lang node --install --link --json

# Python 3 (zero-dependency script; default --lang)
vela plugin new my-py-plugin --lang python --install --link --json

# POSIX Shell (zero-dependency sh script)
vela plugin new my-sh-plugin --lang shell --install --link --json
```

### Quick Language Snippets (`plugin.toml` `command` / `args`)

```toml
# Rust (compiled binary in plugin folder)
command = "./target/release/my-rust-plugin"
args = []

# Go (compiled binary in plugin folder)
command = "./my-go-plugin"
args = []

# Node.js
command = "node"
args = ["main.mjs"]

# Python 3
command = "python3"
args = ["main.py"]

# POSIX Shell
command = "sh"
args = ["main.sh"]
```

## Install & Test Any Example Locally

```bash
vela plugin install ./plugins/header-tagger-node --link --json
vela plugin install ./plugins/echo-rewriter-shell --link --json
vela plugin test ext.header-tagger-node --method describe --json
vela plugin list --json
```

## Run Automated Verification Tests

```bash
python3 plugins/test_plugins.py
```
