# Local gateway (`plasma serve`)

`plasma serve` runs a foreground HTTP gateway that exposes the model providers you already configured in Plasma through one standard API, so other tools on your machine can use them. It only forwards model calls: it runs no agent loop, no tools and keeps no sessions. Stop it with `ctrl+c`.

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

Set `model` to `<provider>/<model>[#effort]`, the same slug as `--model` (for example `openai/gpt-6-sol#high`). A bare model id works when exactly one configured provider offers it. `--model` (or your configured default `model`) supplies the model for requests that name none. Reasoning effort comes from the request model's `#effort` suffix, then the request body: `reasoning_effort` (chat), `reasoning.effort` (responses), or for anthropic `thinking.type: disabled` (effort `none`), else `output_config.effort`, else `thinking.budget_tokens` with `thinking.type: enabled` (up to 2048 is `low`, up to 8192 `medium`, up to 24576 `high`, above that `max`). When the request omits `model`, the default `--model`'s `#effort` suffix applies next. Otherwise the model's default effort applies.

## Access

The gateway listens on `127.0.0.1:8787` by default. A non-loopback `--host` is refused unless a key is set with `--key` or `PLASMA_GATEWAY_KEY`. When a key is set, requests must send it as `Authorization: Bearer <key>` or `x-api-key: <key>`.

When running open on loopback (no key), requests carrying an `Origin` header or a non-loopback `Host` header are rejected with 403 to block browser CSRF and DNS rebinding. `POST` requests must send `Content-Type: application/json` (415 otherwise). Errors use the shape of the chosen API.

## Behavior and limits

- Tool calls pass through to the client; Plasma never runs them.
- Reasoning is returned as `reasoning_content` (chat), `thinking` / `redacted_thinking` blocks (anthropic) or `reasoning` items (responses). Send the blocks or items back unchanged and the model keeps its reasoning between tool calls. They are replayed only when the model's provider speaks the same API: signed `thinking` and `redacted_thinking` blocks to an `anthropic` provider, `reasoning` items with `encrypted_content` to an `openai-responses` provider. Otherwise they are dropped from the request, and signatures the client could not use are not returned. `reasoning_content` in chat history is ignored.
- `system` entries inside anthropic `messages` are sent as user text at the same position; empty ones add nothing. The top-level `system` prompt does not change.
- Images are accepted in user messages and tool results, inline as base64 only: a `data:` URL in `image_url` (chat) or `input_image` (responses), or an `image` block with a `base64` source (anthropic). Image URLs and file ids return 400; the gateway never fetches an image.
- Unsupported stateful or contract-changing fields return 400: `previous_response_id`, `conversation`, `n != 1`, structured output formats (`response_format`, `text.format`, `output_config.format`), forced `tool_choice`, built-in/non-function tools, legacy `functions`/`function_call`, and audio input. `tool_choice: "none"` (or `{"type":"none"}`) omits tools when there is no tool history in the conversation.
- `stop` (chat, a string or an array of strings) and `stop_sequences` (anthropic) are applied by the gateway and never sent to the provider. The reply is cut before the first match in its text, not in reasoning or tool arguments, and ends with finish reason `stop` (chat) or stop reason `stop_sequence` plus the matched `stop_sequence` (anthropic). While streaming, text that could be the start of a sequence is held back until it is clear that it is not. A match cancels the provider call, so usage covers only what the provider had reported by then; most report output tokens last, so it can be 0. An empty or non-string sequence returns 400. The responses API has no stop parameter.
- `background: true` (responses) returns 400.
- Some accepted fields have no effect; see [Ignored fields](#ignored-fields).
- Failed upstream calls are not retried. When the provider says how long to wait, the error response carries it as `retry-after` in whole seconds, rounded up. Upstream errors before the first streamed event return an HTTP error status (`429` for rate limits, `503`/`529` for overload, or the upstream HTTP status); errors after streaming starts are sent as dialect SSE error events (`response.failed` for responses).
- A client disconnect cancels the upstream request.

## Ignored fields

These fields are accepted and have no effect. Any other field this page does not mention is ignored too.

- `openai-chat`:
  - Sampling and output: `temperature`, `top_p`, `frequency_penalty`, `presence_penalty`, `logit_bias`, `logprobs`, `top_logprobs`, `seed`, `modalities`, `audio`, `prediction`, `verbosity`, `web_search_options`, `moderation`.
  - Tools: `parallel_tool_calls`, function `strict`.
  - Messages: `name`, assistant `audio` and `function_call`, image `detail`, `prompt_cache_breakpoint`.
  - Account, caching and transport: `service_tier`, `store`, `metadata`, `user`, `safety_identifier`, `prompt_cache_key`, `prompt_cache_options`, `prompt_cache_retention`, `stream_options.include_obfuscation`.
- `anthropic`:
  - Sampling and output: `temperature`, `top_p`, `top_k`, `thinking.display`, `output_config.task_budget`.
  - Tools: `tool_choice.disable_parallel_tool_use`, tool `strict`, `input_examples`, `defer_loading`, `allowed_callers` and `eager_input_streaming`, `mcp_servers`.
  - Messages: text `citations`, image `transformations`, `tool_use` `caller` and `toolset_name`, `tool_result` `status` and `toolset_name`.
  - Account, caching and transport: `cache_control` (top level, blocks and tools), `container`, `context_management`, `diagnostics`, `inference_geo`, `metadata`, `service_tier`, `speed`, `user_profile_id`, `workspace_id`.
- `openai-responses`:
  - Sampling and output: `temperature`, `top_p`, `top_logprobs`, `text.verbosity`, `include`, `truncation`, `context_management`, `image`, `moderation`, every `reasoning` field except `effort`.
  - Tools: `parallel_tool_calls`, `max_tool_calls`, tool `strict`, `defer_loading`, `allowed_callers` and `output_schema`.
  - Input: `prompt`, item `status`, `phase`, `caller` and `namespace`, image `detail`, `prompt_cache_breakpoint`.
  - Account, caching and transport: `access_programs`, `background_options`, `service_tier`, `store`, `storage_routing`, `metadata`, `user`, `safety_identifier`, `prompt_cache_key`, `prompt_cache_options`, `prompt_cache_retention`, `stream_options`.

## Example

Start the gateway in one terminal:

```sh
plasma serve --api anthropic --port 8787
```

Send a request from another terminal:

```sh
curl http://127.0.0.1:8787/v1/messages -H 'content-type: application/json' \
  -d '{"model":"openai/gpt-6-sol","max_tokens":256,"messages":[{"role":"user","content":"hi"}]}'
```
