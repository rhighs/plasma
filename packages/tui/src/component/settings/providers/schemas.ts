import type { JsonValue } from "@supercode/client"

export type Pkg =
  | "@supercode/ai/providers/openai-compatible"
  | "@supercode/ai/providers/openai-compatible-responses"
  | "@supercode/ai/providers/anthropic-compatible"

export type Json = { readonly [key: string]: JsonValue }

export type Schema = { readonly pkg: Pkg; readonly label: string; readonly short: string; readonly hint: string }

export const SCHEMAS: readonly Schema[] = [
  {
    pkg: "@supercode/ai/providers/openai-compatible",
    label: "OpenAI Chat Completions",
    short: "Chat Completions",
    hint: "vLLM, llama.cpp, LM Studio, Ollama, LiteLLM",
  },
  {
    pkg: "@supercode/ai/providers/openai-compatible-responses",
    label: "OpenAI Responses",
    short: "Responses",
    hint: "OpenAI-style /v1/responses gateways, LiteLLM, vLLM",
  },
  {
    pkg: "@supercode/ai/providers/anthropic-compatible",
    label: "Anthropic Messages",
    short: "Anthropic",
    hint: "Anthropic-compatible gateways and proxies, LiteLLM",
  },
]

export type Model = { id: string; context?: number; output?: number; on: boolean; probed: boolean }
export type Key = { type: "keep" } | { type: "set"; key: string } | { type: "clear" }
export type Draft = { pkg: Pkg; url: string; key: Key; models: Model[]; name: string }

export function rec(val: JsonValue | undefined): Json | undefined {
  if (!val || typeof val !== "object" || Array.isArray(val)) return undefined
  return val as Json
}

export function num(val: JsonValue | undefined) {
  return typeof val === "number" ? val : undefined
}

export function isRef(val: unknown) {
  return typeof val === "string" && /^\{(env|file):/.test(val)
}

export function slug(name: string) {
  return name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
}

export function origin(url: string) {
  try {
    const parsed = new URL(url)
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return undefined
    return parsed.origin
  } catch {
    return undefined
  }
}

export function schema(pkg: JsonValue | undefined) {
  return SCHEMAS.find((s) => s.pkg === pkg)
}

export function prefill(id: string, raw: Json): Draft {
  const settings = rec(raw.settings)
  return {
    pkg: schema(raw.package)?.pkg ?? SCHEMAS[0].pkg,
    url: typeof settings?.baseURL === "string" ? settings.baseURL : "",
    key: { type: "keep" },
    name: typeof raw.name === "string" ? raw.name : id,
    models: Object.entries(rec(raw.models) ?? {}).map(([k, v]) => {
      const limit = rec(rec(v)?.limit)
      return { id: k, context: num(limit?.context), output: num(limit?.output), on: true, probed: false }
    }),
  }
}

export function build(raw: Json | undefined, draft: Draft): { entry: Json; literal?: string } {
  const settings: Record<string, JsonValue> = { ...rec(raw?.settings) }
  const literal = typeof settings.apiKey === "string" && !isRef(settings.apiKey) ? settings.apiKey : undefined
  if (literal !== undefined) delete settings.apiKey
  settings.baseURL = draft.url
  if (draft.models.some((m) => m.on && m.probed)) settings.discover = false
  const prev = rec(raw?.models) ?? {}
  const models = Object.fromEntries(
    draft.models
      .filter((m) => m.on)
      .map((m): [string, Json] => {
        const cur = rec(prev[m.id]) ?? {}
        const limit: Record<string, JsonValue> = { ...rec(cur.limit) }
        if (m.context !== undefined) limit.context = m.context
        if (m.output !== undefined) limit.output = m.output
        return [m.id, Object.keys(limit).length ? { ...cur, limit } : cur]
      }),
  )
  return { entry: { ...raw, package: draft.pkg, name: draft.name, settings, models }, literal }
}

export function disabled(raw: Json) {
  const models = Object.values(rec(raw.models) ?? {})
  return models.length > 0 && models.every((m) => rec(m)?.disabled === true)
}

export function toggle(raw: Json): Json {
  const off = !disabled(raw)
  const models = Object.fromEntries(
    Object.entries(rec(raw.models) ?? {}).map(([k, v]) => {
      const { disabled: _, ...rest } = rec(v) ?? {}
      return [k, off ? { ...rest, disabled: true } : rest]
    }),
  )
  return { ...raw, models }
}
