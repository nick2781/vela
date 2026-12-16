# Header Tagger & KV Decoder (`ext.header-tagger-node`)

Zero-dependency **Node.js** External Plugin SDK example for Vela demonstrating all three JSON-RPC 2.0 hooks (`decode_payload`, `rewrite_request`, and `rewrite_response`).

## How Hooks Surface in Vela UI

| Hook | Behavior in This Example | Where It Appears in Vela |
| --- | --- | --- |
| `decode_payload` | Decodes `application/x-vela-kv` (`key=value;...`) payloads into structured JSON. | **Capture** inspector decoded view with a `Plugin · Header Tagger & KV Decoder (Node.js)` badge. |
| `rewrite_request` | Injects `X-Vela-SDK-Plugin` and `X-Vela-SDK-Runtime` headers (skipped when `X-Vela-Skip-Tagger: 1`). | Mutates outgoing traffic live and shows the `REQ` plugin badge in **Capture**. |
| `rewrite_response` | Injects `X-Vela-Tagged-By` and strips `X-Powered-By` (skipped when `X-Vela-Skip-Tagger: 1`). | Mutates responses live and shows the `RES` plugin badge in **Capture**. |

## Install & Test

```bash
vela plugin install ./plugins/header-tagger-node --link --json
vela plugin test ext.header-tagger-node --method describe --json
```

Quick manual JSON-RPC check:

```bash
node plugins/header-tagger-node/main.mjs <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"decode_payload","params":{"content_type":"application/x-vela-kv","payload_base64":"ZW52PXN0YWdpbmc7cmVnaW9uPXRva3lv"}}
JSON
```
