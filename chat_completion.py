"""Text-only chat requests shared by Diktant and its synthetic benchmark."""

import json


PROVIDERS = {
    "groq": ("api.groq.com", "/openai/v1/chat/completions", "qwen/qwen3.8-27b"),
    "cerebras": ("api.cerebras.ai", "/v1/chat/completions", "qwen-3.8-27b"),
}


class ProviderError(Exception):
    """Keep request headers, response bodies and credentials out of diagnostics."""


def complete(conn, provider, key, draft, instructions, *, limit=256):
    _, path, model = PROVIDERS[provider]
    body = {
        "model": model,
        "reasoning_effort": "none",
        "max_completion_tokens": limit,
        "temperature": 0,
        "stream": False,
        "messages": [
            {"role": "system", "content": instructions},
            {"role": "user", "content": draft},
        ],
    }
    conn.request("POST", path, json.dumps(body, ensure_ascii=False).encode("utf-8"),
                 {"Content-Type": "application/json", "Authorization": "Bearer " + key})
    response = conn.getresponse()
    if response.status != 200:
        raise ProviderError(f"HTTP {response.status}")
    try:
        data = json.loads(response.read(256 * 1024))
        choice, = data["choices"]
        if choice["finish_reason"] != "stop":
            raise ProviderError("incomplete")
        message = choice["message"]
        text = message["content"].strip()
        details = (data.get("usage") or {}).get("completion_tokens_details") or {}
        if (details.get("reasoning_tokens") or message.get("reasoning") or message.get("reasoning_content")
                or "<think>" in text.lower()):
            raise ProviderError("reasoning returned")
        if not text or "\0" in text:
            raise ProviderError("empty or invalid reply")
        return text
    except (AttributeError, KeyError, TypeError, ValueError, RecursionError):
        raise ProviderError("invalid response") from None
