# LLM SSE Stream Decoder (`ext.llm-sse-decoder`)

Official zero-dependency Python 3 JSON-RPC plugin for Vela that decodes streaming LLM `text/event-stream` (SSE) responses into a clean structured transcript.

## Supported Providers

- **OpenAI**: Chat Completions (`chat.completion.chunk` with `delta.content`, `delta.tool_calls`, `usage`) and Responses API (`response.output_text.delta`, `response.function_call_arguments.delta`, `response.completed`).
- **Anthropic**: Messages streaming (`message_start`, `content_block_start`, `content_block_delta` including `text_delta`, `thinking_delta`, `input_json_delta`, and `message_delta`).
- **Google Gemini**: `streamGenerateContent?alt=sse` (`candidates[].content.parts[]`, `functionCall`, `modelVersion`, `usageMetadata`).

## Output Fields

When an SSE stream matches one of the providers above, `decode_payload` returns:

- `provider`: `"openai"`, `"anthropic"`, or `"gemini"`
- `model`: Detected model identifier (if present in chunks or URL)
- `assistant_text`: Aggregated assistant response text across all delta chunks
- `tool_calls`: Reassembled list of `{ "id", "name", "arguments" }` tool invocations
- `usage`: Token usage summary (when emitted by the provider)
- `chunk_count`: Number of provider SSE chunks processed

Non-LLM SSE streams return `null` so Vela passes them through untouched.

## Install & Test

```bash
vela plugin install ./plugins/llm-sse-decoder --link
vela plugin list --json
```

Quick manual JSON-RPC check:

```bash
python3 plugins/llm-sse-decoder/main.py <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"describe","params":{}}
JSON
```
