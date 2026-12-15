#!/usr/bin/env python3
"""Vela official external plugin: LLM SSE Stream Decoder.

Detects OpenAI, Anthropic, and Gemini `text/event-stream` SSE responses and
aggregates incremental delta chunks into a structured JSON transcript.
Zero third-party dependencies (Python 3 standard library only).
"""

from __future__ import annotations

import base64
import json
import sys
from typing import Any

PLUGIN_METADATA: dict[str, Any] = {
    "id": "ext.llm-sse-decoder",
    "name": "LLM SSE Stream Decoder",
    "version": "1.2.0",
    "description": (
        "Aggregates OpenAI, Anthropic, and Gemini text/event-stream SSE deltas "
        "into structured transcripts with tool calls and token usage."
    ),
    "hooks": ["decode_payload"],
    "content_types": ["text/event-stream"],
}


def parse_sse_events(text: str) -> list[tuple[str | None, str]]:
    """Parse SSE text into a list of (event_name, data_payload) tuples."""
    events: list[tuple[str | None, str]] = []
    current_event: str | None = None
    data_lines: list[str] = []

    def flush() -> None:
        nonlocal current_event, data_lines
        if data_lines:
            events.append((current_event, "\n".join(data_lines)))
        current_event = None
        data_lines = []

    for raw_line in text.splitlines():
        line = raw_line.rstrip("\r")
        if line == "":
            flush()
            continue
        if line.startswith(":"):
            continue
        if ":" in line:
            field, value = line.split(":", 1)
            if value.startswith(" "):
                value = value[1:]
        else:
            field, value = line, ""

        if field == "event":
            current_event = value.strip() or None
        elif field == "data":
            data_lines.append(value)

    flush()
    return events


def parse_json_or_raw(text: str) -> Any:
    stripped = text.strip()
    if not stripped:
        return {}
    try:
        return json.loads(stripped)
    except json.JSONDecodeError:
        return stripped


def decode_openai_chat(
    parsed_events: list[tuple[str | None, dict[str, Any]]],
) -> dict[str, Any]:
    model: str | None = None
    text_parts: list[str] = []
    reasoning_parts: list[str] = []
    tool_calls_by_index: dict[int, dict[str, Any]] = {}
    usage: dict[str, Any] | None = None
    finish_reason: str | None = None
    chunk_count = 0

    for _, obj in parsed_events:
        if obj.get("object") != "chat.completion.chunk" and "choices" not in obj:
            if isinstance(obj.get("usage"), dict):
                usage = obj["usage"]
            continue
        chunk_count += 1
        if not model and isinstance(obj.get("model"), str):
            model = obj["model"]
        if isinstance(obj.get("usage"), dict):
            usage = obj["usage"]

        choices = obj.get("choices")
        if not isinstance(choices, list):
            continue
        for choice in choices:
            if not isinstance(choice, dict):
                continue
            if choice.get("finish_reason"):
                finish_reason = str(choice["finish_reason"])
            delta = choice.get("delta")
            if not isinstance(delta, dict):
                continue
            content = delta.get("content")
            if isinstance(content, str):
                text_parts.append(content)
            reasoning = delta.get("reasoning_content")
            if isinstance(reasoning, str):
                reasoning_parts.append(reasoning)
            delta_tools = delta.get("tool_calls")
            if isinstance(delta_tools, list):
                for item in delta_tools:
                    if not isinstance(item, dict):
                        continue
                    idx = int(item.get("index", len(tool_calls_by_index)))
                    entry = tool_calls_by_index.setdefault(
                        idx,
                        {"id": "", "name": "", "arguments_raw": ""},
                    )
                    if item.get("id"):
                        entry["id"] = str(item["id"])
                    fn = item.get("function")
                    if isinstance(fn, dict):
                        if fn.get("name"):
                            entry["name"] = str(fn["name"])
                        if isinstance(fn.get("arguments"), str):
                            entry["arguments_raw"] += fn["arguments"]

    tool_calls = [
        {
            "id": tc["id"],
            "name": tc["name"],
            "arguments": parse_json_or_raw(tc["arguments_raw"]),
        }
        for _, tc in sorted(tool_calls_by_index.items())
    ]

    summary: dict[str, Any] = {
        "provider": "openai",
        "model": model,
        "assistant_text": "".join(text_parts),
        "tool_calls": tool_calls,
        "usage": usage,
        "chunk_count": chunk_count,
    }
    if reasoning_parts:
        summary["reasoning_text"] = "".join(reasoning_parts)
    if finish_reason:
        summary["finish_reason"] = finish_reason
    return {
        "protocol": "LLM-SSE",
        "message_type": "OpenAIChatStream",
        "json": summary,
    }


def decode_openai_responses(
    parsed_events: list[tuple[str | None, dict[str, Any]]],
) -> dict[str, Any]:
    model: str | None = None
    text_parts: list[str] = []
    tool_calls_by_id: dict[str, dict[str, Any]] = {}
    tool_order: list[str] = []
    usage: dict[str, Any] | None = None
    finish_reason: str | None = None
    chunk_count = 0

    for event_name, obj in parsed_events:
        ev_type = str(obj.get("type") or event_name or "")
        if not ev_type.startswith("response."):
            continue
        chunk_count += 1
        response_obj = obj.get("response")
        if isinstance(response_obj, dict):
            if not model and isinstance(response_obj.get("model"), str):
                model = response_obj["model"]
            if isinstance(response_obj.get("usage"), dict):
                usage = response_obj["usage"]
            if response_obj.get("status"):
                finish_reason = str(response_obj["status"])

        if ev_type == "response.output_text.delta":
            delta = obj.get("delta")
            if isinstance(delta, str):
                text_parts.append(delta)
        elif ev_type == "response.output_item.added":
            item = obj.get("item")
            if isinstance(item, dict) and item.get("type") == "function_call":
                call_id = str(item.get("call_id") or item.get("id") or f"call_{len(tool_order)}")
                if call_id not in tool_calls_by_id:
                    tool_order.append(call_id)
                    tool_calls_by_id[call_id] = {
                        "id": call_id,
                        "name": str(item.get("name") or ""),
                        "arguments_raw": str(item.get("arguments") or ""),
                    }
        elif ev_type == "response.function_call_arguments.delta":
            call_id = str(obj.get("item_id") or obj.get("call_id") or "call_0")
            entry = tool_calls_by_id.get(call_id)
            if entry is None:
                # Match most recently opened tool call if item_id differs from call_id
                if tool_order:
                    entry = tool_calls_by_id[tool_order[-1]]
                else:
                    tool_order.append(call_id)
                    entry = {"id": call_id, "name": "", "arguments_raw": ""}
                    tool_calls_by_id[call_id] = entry
            delta = obj.get("delta")
            if isinstance(delta, str):
                entry["arguments_raw"] += delta

    tool_calls = [
        {
            "id": tool_calls_by_id[cid]["id"],
            "name": tool_calls_by_id[cid]["name"],
            "arguments": parse_json_or_raw(tool_calls_by_id[cid]["arguments_raw"]),
        }
        for cid in tool_order
    ]

    summary: dict[str, Any] = {
        "provider": "openai",
        "model": model,
        "assistant_text": "".join(text_parts),
        "tool_calls": tool_calls,
        "usage": usage,
        "chunk_count": chunk_count,
    }
    if finish_reason:
        summary["finish_reason"] = finish_reason
    return {
        "protocol": "LLM-SSE",
        "message_type": "OpenAIResponsesStream",
        "json": summary,
    }


def decode_anthropic(
    parsed_events: list[tuple[str | None, dict[str, Any]]],
) -> dict[str, Any]:
    model: str | None = None
    text_parts: list[str] = []
    thinking_parts: list[str] = []
    tool_blocks: dict[int, dict[str, Any]] = {}
    usage: dict[str, Any] = {}
    stop_reason: str | None = None
    chunk_count = 0

    for event_name, obj in parsed_events:
        ev_type = str(obj.get("type") or event_name or "")
        if not ev_type:
            continue
        chunk_count += 1

        if ev_type == "message_start":
            msg = obj.get("message")
            if isinstance(msg, dict):
                if isinstance(msg.get("model"), str):
                    model = msg["model"]
                if isinstance(msg.get("usage"), dict):
                    usage.update(msg["usage"])
        elif ev_type == "content_block_start":
            idx = int(obj.get("index", len(tool_blocks)))
            block = obj.get("content_block")
            if isinstance(block, dict):
                btype = block.get("type")
                if btype == "tool_use":
                    tool_blocks[idx] = {
                        "id": str(block.get("id") or ""),
                        "name": str(block.get("name") or ""),
                        "input_raw": "",
                        "initial_input": block.get("input"),
                    }
                elif btype == "text" and isinstance(block.get("text"), str) and block["text"]:
                    text_parts.append(block["text"])
        elif ev_type == "content_block_delta":
            idx = int(obj.get("index", 0))
            delta = obj.get("delta")
            if isinstance(delta, dict):
                dtype = delta.get("type")
                if dtype == "text_delta" and isinstance(delta.get("text"), str):
                    text_parts.append(delta["text"])
                elif dtype == "thinking_delta" and isinstance(delta.get("thinking"), str):
                    thinking_parts.append(delta["thinking"])
                elif dtype == "input_json_delta" and isinstance(delta.get("partial_json"), str):
                    block = tool_blocks.setdefault(
                        idx,
                        {"id": "", "name": "", "input_raw": "", "initial_input": None},
                    )
                    block["input_raw"] += delta["partial_json"]
        elif ev_type == "message_delta":
            delta = obj.get("delta")
            if isinstance(delta, dict) and delta.get("stop_reason"):
                stop_reason = str(delta["stop_reason"])
            if isinstance(obj.get("usage"), dict):
                usage.update(obj["usage"])

    if "input_tokens" in usage and "output_tokens" in usage and "total_tokens" not in usage:
        if isinstance(usage["input_tokens"], int) and isinstance(usage["output_tokens"], int):
            usage["total_tokens"] = usage["input_tokens"] + usage["output_tokens"]

    tool_calls = []
    for _, tb in sorted(tool_blocks.items()):
        args = parse_json_or_raw(tb["input_raw"]) if tb["input_raw"] else (tb["initial_input"] or {})
        tool_calls.append({"id": tb["id"], "name": tb["name"], "arguments": args})

    summary: dict[str, Any] = {
        "provider": "anthropic",
        "model": model,
        "assistant_text": "".join(text_parts),
        "tool_calls": tool_calls,
        "usage": usage or None,
        "chunk_count": chunk_count,
    }
    if thinking_parts:
        summary["thinking_text"] = "".join(thinking_parts)
    if stop_reason:
        summary["finish_reason"] = stop_reason
    return {
        "protocol": "LLM-SSE",
        "message_type": "AnthropicMessageStream",
        "json": summary,
    }


def decode_gemini(
    parsed_events: list[tuple[str | None, dict[str, Any]]],
    url: str,
) -> dict[str, Any]:
    model: str | None = None
    text_parts: list[str] = []
    tool_calls: list[dict[str, Any]] = []
    usage: dict[str, Any] | None = None
    finish_reason: str | None = None
    chunk_count = 0

    for _, obj in parsed_events:
        if "candidates" not in obj and "usageMetadata" not in obj:
            continue
        chunk_count += 1
        if not model and isinstance(obj.get("modelVersion"), str):
            model = obj["modelVersion"]
        if isinstance(obj.get("usageMetadata"), dict):
            meta = obj["usageMetadata"]
            usage = {
                "prompt_tokens": meta.get("promptTokenCount"),
                "completion_tokens": meta.get("candidatesTokenCount"),
                "total_tokens": meta.get("totalTokenCount"),
            }
            usage = {k: v for k, v in usage.items() if v is not None}

        candidates = obj.get("candidates")
        if not isinstance(candidates, list):
            continue
        for cand in candidates:
            if not isinstance(cand, dict):
                continue
            if cand.get("finishReason"):
                finish_reason = str(cand["finishReason"])
            content = cand.get("content")
            if not isinstance(content, dict):
                continue
            parts = content.get("parts")
            if not isinstance(parts, list):
                continue
            for part in parts:
                if not isinstance(part, dict):
                    continue
                if isinstance(part.get("text"), str):
                    text_parts.append(part["text"])
                fn_call = part.get("functionCall")
                if isinstance(fn_call, dict):
                    tool_calls.append(
                        {
                            "id": str(fn_call.get("id") or f"call_{len(tool_calls)}"),
                            "name": str(fn_call.get("name") or ""),
                            "arguments": fn_call.get("args") or {},
                        }
                    )

    if not model and "/models/" in url:
        after = url.split("/models/", 1)[1]
        model = after.split(":", 1)[0].split("/", 1)[0].split("?", 1)[0] or None

    summary: dict[str, Any] = {
        "provider": "gemini",
        "model": model,
        "assistant_text": "".join(text_parts),
        "tool_calls": tool_calls,
        "usage": usage,
        "chunk_count": chunk_count,
    }
    if finish_reason:
        summary["finish_reason"] = finish_reason
    return {
        "protocol": "LLM-SSE",
        "message_type": "GeminiGenerateStream",
        "json": summary,
    }


def detect_provider(
    parsed_events: list[tuple[str | None, dict[str, Any]]],
) -> str | None:
    anthropic_types = {
        "message_start",
        "content_block_start",
        "content_block_delta",
        "content_block_stop",
        "message_delta",
        "message_stop",
    }
    for event_name, obj in parsed_events:
        ev_type = str(obj.get("type") or event_name or "")
        if obj.get("object") == "chat.completion.chunk" or isinstance(obj.get("choices"), list):
            return "openai_chat"
        if ev_type.startswith("response."):
            return "openai_responses"
        if ev_type in anthropic_types:
            return "anthropic"
        if isinstance(obj.get("candidates"), list):
            return "gemini"
    return None


def handle_decode_payload(params: dict[str, Any]) -> dict[str, Any] | None:
    payload_b64 = params.get("payload_base64")
    if not isinstance(payload_b64, str) or not payload_b64:
        return None
    try:
        raw = base64.b64decode(payload_b64)
    except Exception:
        return None

    text = raw.decode("utf-8", errors="replace")
    sse_events = parse_sse_events(text)
    if not sse_events:
        return None

    parsed_events: list[tuple[str | None, dict[str, Any]]] = []
    for event_name, data in sse_events:
        stripped = data.strip()
        if not stripped or stripped == "[DONE]":
            continue
        try:
            obj = json.loads(stripped)
        except json.JSONDecodeError:
            continue
        if isinstance(obj, dict):
            parsed_events.append((event_name, obj))

    if not parsed_events:
        return None

    provider = detect_provider(parsed_events)
    if provider == "openai_chat":
        return decode_openai_chat(parsed_events)
    if provider == "openai_responses":
        return decode_openai_responses(parsed_events)
    if provider == "anthropic":
        return decode_anthropic(parsed_events)
    if provider == "gemini":
        return decode_gemini(parsed_events, str(params.get("url") or ""))
    return None


def main() -> None:
    line = sys.stdin.readline()
    if not line or not line.strip():
        return
    try:
        req = json.loads(line)
    except json.JSONDecodeError as exc:
        resp = {
            "jsonrpc": "2.0",
            "id": None,
            "error": {"code": -32700, "message": f"Parse error: {exc}"},
        }
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
        return

    req_id = req.get("id", 1)
    method = req.get("method")
    params = req.get("params") if isinstance(req.get("params"), dict) else {}

    if method == "describe":
        result: Any = PLUGIN_METADATA
    elif method == "decode_payload":
        result = handle_decode_payload(params)
    else:
        result = None

    resp = {"jsonrpc": "2.0", "id": req_id, "result": result}
    sys.stdout.write(json.dumps(resp, ensure_ascii=False) + "\n")
    sys.stdout.flush()


if __name__ == "__main__":
    main()
