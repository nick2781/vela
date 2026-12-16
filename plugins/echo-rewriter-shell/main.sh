#!/bin/sh
# Vela External Plugin SDK Example (POSIX sh, zero dependencies).
#
# Reads a single-line JSON-RPC 2.0 request from stdin and emits a single-line
# JSON-RPC 2.0 response on stdout. Send any diagnostic logs to stderr (`>&2`).

set -eu

IFS= read -r LINE || exit 0
[ -n "$LINE" ] || exit 0

# Extract numeric JSON-RPC id (defaults to 1 if omitted or non-numeric)
REQ_ID=$(printf '%s\n' "$LINE" | sed -n 's/.*"id"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p')
[ -n "$REQ_ID" ] || REQ_ID=1

case "$LINE" in
  *'"method"'*'"describe"'*)
    printf '{"jsonrpc":"2.0","id":%s,"result":{"id":"ext.echo-rewriter-shell","name":"Echo Header Rewriter (Shell)","version":"1.3.0","runtime":"shell","hooks":["rewrite_request","rewrite_response"],"content_types":[]}}\n' "$REQ_ID"
    ;;
  *'"method"'*'"rewrite_request"'*)
    case "$LINE" in
      *'x-vela-skip-shell'*'1'*|*'X-Vela-Skip-Shell'*'1'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":null}\n' "$REQ_ID"
        ;;
      *)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"set_headers":{"X-Vela-Shell-Hook":"request"}}}\n' "$REQ_ID"
        ;;
    esac
    ;;
  *'"method"'*'"rewrite_response"'*)
    case "$LINE" in
      *'x-vela-skip-shell'*'1'*|*'X-Vela-Skip-Shell'*'1'*)
        printf '{"jsonrpc":"2.0","id":%s,"result":null}\n' "$REQ_ID"
        ;;
      *)
        printf '{"jsonrpc":"2.0","id":%s,"result":{"set_headers":{"X-Vela-Shell-Hook":"response"}}}\n' "$REQ_ID"
        ;;
    esac
    ;;
  *)
    printf '{"jsonrpc":"2.0","id":%s,"result":null}\n' "$REQ_ID"
    ;;
esac
