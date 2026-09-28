export * as ProviderProbe from "./probe.js"

import { Provider } from "@supercode/schema/provider"
import { Cause, Effect, Schema } from "effect"
import { HttpClient, HttpClientError, HttpClientRequest, HttpClientResponse } from "effect/unstable/http"

export class InvalidURLError extends Schema.TaggedError<InvalidURLError>()("ProviderProbe.InvalidURLError", {
  message: Schema.String,
}) {}

export const RemoteModel = Schema.Struct({
  id: Schema.String,
  context_length: Schema.optional(Schema.Number),
  max_model_len: Schema.optional(Schema.Number),
})
export type RemoteModel = typeof RemoteModel.Type
const Body = Schema.Struct({ data: Schema.Array(RemoteModel) })

export type Auth = {
  readonly key?: string
  readonly anthropic?: boolean
  readonly headers?: Readonly<Record<string, string>>
}

export const request = (baseURL: string, auth: Auth = {}) => {
  const req = HttpClientRequest.get(`${baseURL.replace(/\/+$/, "")}/models`).pipe(
    HttpClientRequest.acceptJson,
    HttpClientRequest.setHeaders(auth.headers ?? {}),
  )
  if (auth.anthropic)
    return req.pipe(
      HttpClientRequest.setHeaders({
        "anthropic-version": "2023-06-01",
        ...(auth.key ? { "x-api-key": auth.key } : {}),
      }),
    )
  return auth.key ? req.pipe(HttpClientRequest.bearerToken(auth.key)) : req
}

export const decode = (res: HttpClientResponse.HttpClientResponse) =>
  HttpClientResponse.schemaBodyJson(Body)(res).pipe(
    Effect.map((body) => body.data.filter((m) => m.id.length > 0).toSorted((a, b) => a.id.localeCompare(b.id))),
  )

export const context = (m: RemoteModel) => {
  const n = m.context_length ?? m.max_model_len
  return n !== undefined && Number.isInteger(n) && n > 0 ? n : undefined
}

type Outcome = Omit<Provider.ProbeResult, "ms">

const TIMEOUT = "5 seconds"
const ERROR_LIMIT = 500

export const clean = (text: string) => text.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "")

const pick = (v: unknown): string | undefined => {
  if (typeof v === "string") return v
  if (typeof v === "object" && v !== null && "message" in v && typeof v.message === "string") return v.message
  return undefined
}

const remoteMessage = (text: string) => {
  const parsed: unknown = (() => {
    try {
      return JSON.parse(text)
    } catch {
      return undefined
    }
  })()
  const nested = typeof parsed === "object" && parsed !== null && "error" in parsed ? pick(parsed.error) : undefined
  return clean(nested ?? pick(parsed) ?? text)
    .trim()
    .slice(0, ERROR_LIMIT)
}

const describe = (err: unknown) => {
  if (Cause.isTimeoutError(err)) return `Timed out after ${TIMEOUT}`
  if (HttpClientError.isHttpClientError(err) && err.reason.cause instanceof Error)
    return `${err.message}: ${err.reason.cause.message}`
  return err instanceof Error ? err.message : String(err)
}

export const probe = Effect.fn("ProviderProbe.probe")(function* (input: Provider.ProbeInput) {
  const baseURL = input.baseURL.trim()
  const url = URL.canParse(baseURL) ? new URL(baseURL) : undefined
  if (!url || (url.protocol !== "http:" && url.protocol !== "https:"))
    return yield* new InvalidURLError({ message: "Base URL must be an http or https URL" })
  const http = yield* HttpClient.HttpClient
  const req = request(baseURL, {
    key: input.key || undefined,
    headers: input.headers,
    anthropic: input.package === "@supercode/ai/providers/anthropic-compatible",
  })
  const start = Date.now()
  const result = yield* Effect.gen(function* () {
    const res = yield* http.execute(req)
    if (res.status === 404)
      return {
        ok: false,
        status: 404,
        models: [],
        error: `No model list at ${req.url} (404)`,
      } satisfies Outcome
    if (res.status < 200 || res.status >= 300) {
      const text = yield* res.text.pipe(Effect.orElseSucceed(() => ""))
      return {
        ok: false,
        status: res.status,
        models: [],
        error: remoteMessage(text) || `HTTP ${res.status}`,
      } satisfies Outcome
    }
    const models = yield* decode(res)
    return {
      ok: true,
      status: res.status,
      models: models.map((m) => {
        const n = context(m)
        return n === undefined ? { id: m.id } : { id: m.id, context: n }
      }),
    } satisfies Outcome
  }).pipe(
    Effect.scoped,
    Effect.timeout(TIMEOUT),
    Effect.catch((err) =>
      Effect.succeed({
        ok: false,
        models: [],
        error: clean(describe(err)),
      } satisfies Outcome),
    ),
  )
  const out: Provider.ProbeResult = { ...result, ms: Date.now() - start }
  return out
})
