import { define } from "@supercode/plugin/effect/plugin"
import type { Document, Entry } from "@supercode/schema/config"
import { Duration, Effect, Stream } from "effect"
import { HttpClient } from "effect/unstable/http"
import { Config } from "../../config.js"
import { Integration } from "../../integration.js"
import { Model } from "../../model.js"
import { Provider } from "../../provider.js"
import { ProviderProbe } from "../../provider/probe.js"
import type { PluginInternal } from "../internal.js"

const PACKAGES = new Set(["@supercode/ai/providers/openai-compatible", "@ai-sdk/openai-compatible"])
// These have their own discovery plugins with richer metadata.
const DEDICATED = new Set(["lmstudio", "ollama", "vllm"])

type RemoteModel = ProviderProbe.RemoteModel

/**
 * Adds the models an OpenAI-compatible server lists at `{baseURL}/models` to configured providers. Discovery is on by
 * default for loopback endpoints and opt-in (`settings.discover: true`) for any other endpoint; failures keep the
 * last successful list. Models declared in configuration or the catalog always win over discovered ones.
 */
export function make(interval: Duration.Input = "1 minute", timeout: Duration.Input = "2 seconds") {
  return define({
    id: "supercode.provider.discovery",
    effect: Effect.fn(function* (ctx) {
      const http = HttpClient.filterStatusOk(yield* HttpClient.HttpClient)
      const integrations = yield* Integration.Service
      const discovered = new Map<string, readonly RemoteModel[]>()

      const discover = Effect.fn("ProviderDiscoveryPlugin.discover")(function* (target: Target) {
        const apiKey = target.apiKey ?? (yield* storedKey(integrations, target.providerID))
        return yield* http
          .execute(ProviderProbe.request(target.baseURL, { key: apiKey }))
          .pipe(Effect.flatMap(ProviderProbe.decode), Effect.timeout(timeout))
      })

      const refresh = Effect.fn("ProviderDiscoveryPlugin.refresh")(function* (entries: readonly Entry[]) {
        const current = targets(entries)
        const results = yield* Effect.forEach(
          current,
          (target) =>
            discover(target).pipe(
              Effect.map((models) => [target.providerID, models] as const),
              // Errors are non-fatal: keep the last successful list instead of flickering model availability.
              Effect.catch((error) =>
                Effect.logDebug("model discovery failed", { providerID: target.providerID, error }).pipe(
                  Effect.as([target.providerID, discovered.get(target.providerID)] as const),
                ),
              ),
            ),
          { concurrency: "unbounded" },
        )
        const next = new Map(results.flatMap(([id, models]) => (models ? [[id, models] as const] : [])))
        if (JSON.stringify([...next]) === JSON.stringify([...discovered])) return false
        discovered.clear()
        next.forEach((models, id) => discovered.set(id, models))
        return true
      })

      const config = yield* Config.Service
      const rediscover = config.entries().pipe(
        Effect.flatMap(refresh),
        Effect.flatMap((changed) => (changed ? ctx.provider.reload() : Effect.void)),
      )
      // The first discovery completes before activation settles, so a resumed session finds its discovered model.
      yield* config.entries().pipe(Effect.flatMap(refresh))
      yield* ctx.event.subscribe().pipe(
        Stream.filter((event) => event.type === "config.updated"),
        Stream.runForEach(() => rediscover),
        Effect.forkScoped({ startImmediately: true }),
      )
      yield* rediscover.pipe(Effect.delay(interval), Effect.forever, Effect.forkScoped)

      yield* ctx.provider.transform((providers) => {
        for (const [providerID, models] of discovered) {
          const record = providers.get(Provider.ID.make(providerID))
          if (!record) continue
          for (const item of models) {
            const id = Model.ID.make(item.id)
            if (record.models.has(id)) continue
            providers.models.update(record.provider.id, id, (model) => {
              model.modelID = id
              model.name = item.id
              // The listing reports no capabilities, so assume text only rather than send images a model cannot read.
              model.capabilities = { tools: true, input: ["text"], output: ["text"] }
              const context = ProviderProbe.context(item)
              if (context !== undefined) model.limit.context = context
            })
          }
        }
      })
    }),
  } satisfies PluginInternal.InternalPlugin)
}

export const ProviderDiscoveryPlugin = make()

type Target = { readonly providerID: string; readonly baseURL: string; readonly apiKey?: string }

function targets(entries: readonly Entry[]): Target[] {
  const providers = entries
    .filter((entry): entry is Document => entry.type === "document")
    .flatMap((entry) => Object.entries(entry.info.providers ?? {}))
    .reduce(
      (result, [id, item]) =>
        result.set(id, {
          package: item.package ?? result.get(id)?.package,
          settings: Provider.mergeOverlay(result.get(id)?.settings, item.settings),
        }),
      new Map<string, { package?: string; settings?: ReturnType<typeof Provider.mergeOverlay> }>(),
    )
  return [...providers].flatMap(([providerID, item]) => {
    const baseURL = typeof item.settings?.baseURL === "string" ? item.settings.baseURL.replace(/\/+$/, "") : undefined
    if (DEDICATED.has(providerID) || !PACKAGES.has(Provider.packageName(item.package) ?? "") || !baseURL) return []
    if (baseURL.includes("${") || !URL.canParse(baseURL)) return []
    const url = new URL(baseURL)
    if (url.protocol !== "http:" && url.protocol !== "https:") return []
    const discover = item.settings?.discover
    if (!(typeof discover === "boolean" ? discover : isLoopback(url.hostname))) return []
    const apiKey = item.settings?.apiKey
    return [{ providerID, baseURL, ...(typeof apiKey === "string" && apiKey !== "" ? { apiKey } : {}) }]
  })
}

function isLoopback(hostname: string) {
  return hostname === "localhost" || hostname.endsWith(".localhost") || hostname === "[::1]" || /^127\./.test(hostname)
}

const storedKey = Effect.fnUntraced(function* (integrations: Integration.Interface, providerID: string) {
  const connection = yield* integrations.connection.active(Integration.ID.make(providerID))
  if (!connection) return undefined
  const credential = yield* integrations.connection.resolve(connection)
  if (!credential) return undefined
  return credential.type === "key" ? credential.key : credential.access
})
