# Local gateway (`plasma serve`)

`plasma serve` runs a foreground HTTP gateway that exposes the model providers and logins you already configured in Plasma through one standard API, so other tools on your machine can use them. It only forwards model calls: it runs no agent loop, no tools and keeps no sessions. Stop it with `ctrl+c`.

```sh
plasma serve [--api openai-chat|anthropic|openai-responses] [--host <addr>] [--port <n>] [--key <token>] [--dir <path>] [--model <provider>/<model>]
```

One process serves one API, chosen with `--api`:

| `--api` | Endpoint | Streaming |
| --- | --- | --- |
| `openai-chat` (default) | `POST /v1/chat/completions` | SSE chunks ending in `data: [DONE]` |
| `anthropic` | `POST /v1/messages` | `message_start` ... `message_stop` events |
| `openai-responses` | `POST /v1/responses` | `response.*` events |

Every mode also serves `GET /v1/models`, listing `<provider>/<model>` for each provider that has credentials (loaded from `config.toml` and cached/discovered provider model catalogs).

## Models

Set `model` to `<provider>/<model>[#effort]`, the same slug as `--model` (for example `chatgpt/gpt-6-sol#high`). A bare model id works when exactly one configured provider offers it. `--model` (or your configured default `model`) supplies the model for requests that name none. Reasoning effort comes from the request model's `#effort` suffix, then the request body: `reasoning_effort` (chat), `reasoning.effort` (responses), or for anthropic `thinking.type: disabled` (effort `none`), else `output_config.effort`, else `thinking.budget_tokens` with `thinking.type: enabled` (up to 2048 is `low`, up to 8192 `medium`, up to 24576 `high`, above that `max`). When the request omits `model`, the default `--model`'s `#effort` suffix applies next. Otherwise the model's default effort applies.

## Access

The gateway listens on `127.0.0.1:8787` by default. A non-loopback `--host` is refused unless a key is set with `--key` or `PLASMA_GATEWAY_KEY`. When a key is set, requests must send it as `Authorization: Bearer <key>` or `x-api-key: <key>`.

When running open on loopback (no key), requests carrying an `Origin` header or a non-loopback `Host` header are rejected with 403 to block browser CSRF and DNS rebinding. `POST` requests must send `Content-Type: application/json` (415 otherwise). Errors use the shape of the chosen API.

## Behavior and limits

- Tool calls pass through to the client; Plasma never runs them.
- Reasoning text is returned in `reasoning_content` (chat) and `thinking` / `redacted_thinking` blocks (anthropic). The responses API drops it. Reasoning blocks from earlier turns are not replayed.
- Unsupported stateful or contract-changing fields return 400: `previous_response_id`, `conversation`, `n != 1`, structured output formats (`response_format`, `text.format`, `output_config.format`), forced `tool_choice`, built-in/non-function tools, legacy `functions`/`function_call`, images, and audio. `tool_choice: "none"` (or `{"type":"none"}`) omits tools when there is no tool history in the conversation.
- `temperature`, `top_p`, and stop sequences are ignored.
- Failed upstream calls are not retried. Upstream errors before the first streamed event return an HTTP error status (`429` for rate limits, `503`/`529` for overload, or the upstream HTTP status); errors after streaming starts are sent as dialect SSE error events (`response.failed` for responses).
- A client disconnect cancels the upstream request.

## Example

Start the gateway in one terminal:

```sh
plasma serve --api anthropic --port 8787
```

Send a request from another terminal:

```sh
curl http://127.0.0.1:8787/v1/messages -H 'content-type: application/json' \
  -d '{"model":"chatgpt/gpt-6-sol","max_tokens":256,"messages":[{"role":"user","content":"hi"}]}'
```
