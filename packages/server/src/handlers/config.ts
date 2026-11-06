import { Config } from "@plasma/core/config"
import { HarnessConfig } from "@plasma/core/harness/config"
import { Aclp } from "@plasma/core/aclp/index"
import { Document } from "@plasma/schema/config"
import { Model } from "@plasma/core/model"
import { ConfigACLP } from "@plasma/schema/config/aclp"
import { ConfigModel } from "@plasma/schema/config/model"
import { ConfigSettings } from "@plasma/schema/config/settings"
import { ShellSelect } from "@plasma/core/shell/select"
import { Effect, Option, Schema } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { ConfigGlobalInvalidError, ConfigInvalidError, InvalidRequestError } from "@plasma/protocol/errors"
import { catalogReady } from "../location"

export const ConfigHandler = HttpApiBuilder.group(Api, "server.config", (handlers) =>
  handlers
    .handle("config.get", () =>
      Config.Service.use((config) =>
        config.entries().pipe(Effect.map((entries) => entries.map(HarnessConfig.redactEntry))),
      ),
    )
    .handle(
      "config.safeSettings",
      Effect.fn(function* () {
        yield* catalogReady
        const config = yield* Config.Service
        const models = yield* Model.Service
        const [entries, available, fallback, global] = yield* Effect.all([
          config.entries(),
          models.available(),
          models.default(),
          config.global ? config.global().pipe(Effect.orDie) : Effect.succeed({} as Record<string, Schema.Json>),
        ])
        const documents = entries.filter((entry): entry is Document => entry.type === "document")
        const verified = (selection: ConfigModel.Selection | undefined) => {
          if (!selection) return undefined
          const match = available.find(
            (model) => model.providerID === selection.providerID && model.id === selection.model,
          )
          if (!match || (selection.variant && !match.variants.some((variant) => variant.id === selection.variant)))
            return undefined
          return {
            providerID: match.providerID,
            id: match.id,
            ...(selection.variant ? { variant: selection.variant } : {}),
          }
        }
        const globalSelection = Option.getOrUndefined(
          Schema.decodeUnknownOption(ConfigModel.Selection)(global["model"]),
        )
        const globalTiers = Option.getOrUndefined(Schema.decodeUnknownOption(ConfigModel.Tiers)(global["model_tiers"]))
        const globalAgents = Option.getOrUndefined(
          Schema.decodeUnknownOption(
            Schema.Record(Schema.String, Schema.Struct({ model: ConfigModel.Selection.pipe(Schema.optional) })),
          )(global["agents"]),
        )
        const selected = Config.latest(entries, "model")
        const effective = verified(selected)
        const globalModel = verified(globalSelection)
        const model =
          effective ??
          (selected
            ? undefined
            : fallback
              ? { providerID: fallback.model.providerID, id: fallback.model.id }
              : undefined)
        return {
          ...(model ? { model } : {}),
          modelSource: selected
            ? model
              ? ("configured" as const)
              : ("unavailable" as const)
            : fallback
              ? ("default" as const)
              : ("unavailable" as const),
          ...(globalModel ? { globalModel } : {}),
          globalDiffers: Boolean(globalModel && model && JSON.stringify(model) !== JSON.stringify(globalModel)),
          tiers: ConfigModel.Tier.literals.map((tier) => {
            const selected = verified(
              documents.findLast((entry) => entry.info.model_tiers?.[tier])?.info.model_tiers?.[tier],
            )
            const globalModel = verified(globalTiers?.[tier])
            return {
              tier,
              ...(selected ? { model: selected } : {}),
              ...(globalModel ? { globalModel } : {}),
              globalDiffers: JSON.stringify(selected) !== JSON.stringify(globalModel),
            }
          }),
          agents: [...new Set(documents.flatMap((entry) => Object.keys(entry.info.agents ?? {})))].flatMap((id) => {
            const override = documents.findLast((entry) => entry.info.agents?.[id])?.info.agents?.[id]
            if (override?.disabled) return []
            const effective = documents.findLast((entry) => entry.info.agents?.[id]?.model)?.info.agents?.[id]
            const ref = verified(effective?.model)
            const globalModel = verified(globalAgents?.[id]?.model)
            return /^[a-zA-Z][a-zA-Z0-9_.-]*$/.test(id) && ref
              ? [
                  {
                    id,
                    model: ref,
                    ...(globalModel ? { globalModel } : {}),
                    globalDiffers: JSON.stringify(ref) !== JSON.stringify(globalModel),
                  },
                ]
              : []
          }),
        } satisfies ConfigSettings.Summary
      }),
    )
    .handle(
      "config.updateSafeSettings",
      Effect.fn(function* (ctx) {
        yield* catalogReady
        const config = yield* Config.Service
        const models = yield* Model.Service
        const available = yield* models.available()
        const encode = (ref: NonNullable<ConfigSettings.Patch["model"]>) => {
          const match = available.find((model) => model.providerID === ref.providerID && model.id === ref.id)
          if (!match || (ref.variant && !match.variants.some((variant) => variant.id === ref.variant))) return undefined
          return `${match.providerID}/${match.id}${ref.variant ? `#${ref.variant}` : ""}`
        }
        const refs = [
          ctx.payload.model,
          ...Object.values(ctx.payload.model_tiers ?? {}),
          ...Object.values(ctx.payload.agents ?? {}).map((entry) => entry.model),
        ]
        if (refs.some((ref) => ref && !encode(ref)))
          return yield* new InvalidRequestError({
            message: "Model or variant is not in the current server catalog",
            field: "model",
          })
        if (Object.keys(ctx.payload.agents ?? {}).some((id) => !/^[a-zA-Z][a-zA-Z0-9_.-]*$/.test(id)))
          return yield* new InvalidRequestError({ message: "Invalid agent ID", field: "agents" })
        const aclp = ctx.payload.aclp?.providers ?? {}
        if (Object.keys(aclp).some((id) => !/^[a-zA-Z][a-zA-Z0-9_.-]*$/.test(id)))
          return yield* new InvalidRequestError({ message: "Invalid context provider ID", field: "aclp" })
        const known = Aclp.providers(yield* config.entries())
        if (Object.entries(aclp).some(([id, change]) => change && !known.has(id) && !change.command?.length))
          return yield* new InvalidRequestError({ message: "A new context provider needs a command", field: "aclp" })
        if (!config.update) return yield* Effect.die(new Error("Config updates are unavailable"))
        const patch = {
          ...(ctx.payload.aclp
            ? {
                aclp: {
                  providers: Object.fromEntries(
                    Object.entries(aclp).flatMap(([id, change]): [string, ConfigACLP.Provider | null][] => {
                      if (!change) return [[id, null]]
                      const command = change.command ?? known.get(id)?.command
                      return command ? [[id, { ...known.get(id), ...change, command }]] : []
                    }),
                  ),
                },
              }
            : {}),
          ...(ctx.payload.model !== undefined ? { model: ctx.payload.model ? encode(ctx.payload.model) : null } : {}),
          ...(ctx.payload.model_tiers
            ? {
                model_tiers: Object.fromEntries(
                  Object.entries(ctx.payload.model_tiers).map(([tier, ref]) => [tier, ref ? encode(ref) : null]),
                ),
              }
            : {}),
          ...(ctx.payload.agents
            ? {
                agents: Object.fromEntries(
                  Object.entries(ctx.payload.agents).map(([id, agent]) => [
                    id,
                    { model: agent.model ? encode(agent.model) : null },
                  ]),
                ),
              }
            : {}),
        }
        if (Object.keys(patch).length === 0) return
        yield* config.update(patch).pipe(
          Effect.catchTags({
            "Config.PatchInvalid": (error) =>
              Effect.fail(new ConfigInvalidError({ path: error.path.join("."), message: error.message })),
            "Config.GlobalInvalid": (error) =>
              Effect.fail(new ConfigGlobalInvalidError({ file: error.file, message: error.message })),
          }),
          Effect.orDie,
        )
      }),
    )
    .handle(
      "config.update",
      Effect.fn(function* (ctx) {
        const config = yield* Config.Service
        if (!config.update) return yield* Effect.die(new Error("Config updates are unavailable"))
        return yield* config.update(ctx.payload).pipe(
          Effect.catchTags({
            "Config.PatchInvalid": (error) =>
              Effect.fail(new ConfigInvalidError({ path: error.path.join("."), message: error.message })),
            "Config.GlobalInvalid": (error) =>
              Effect.fail(new ConfigGlobalInvalidError({ file: error.file, message: error.message })),
          }),
          Effect.orDie,
        )
      }),
    )
    .handle(
      "config.global",
      Effect.fn(function* () {
        const config = yield* Config.Service
        if (!config.global) return yield* Effect.die(new Error("Global config reads are unavailable"))
        return yield* config.global().pipe(
          Effect.map(HarnessConfig.redactGlobal),
          Effect.catchTag("Config.GlobalInvalid", (error) =>
            Effect.fail(new ConfigGlobalInvalidError({ file: error.file, message: error.message })),
          ),
          Effect.orDie,
        )
      }),
    )
    .handle(
      "config.shells",
      Effect.fn(function* () {
        const shell = yield* ShellSelect.Service
        if (!shell.list) return yield* Effect.die(new Error("Shell discovery is unavailable"))
        return yield* shell.list()
      }),
    ),
)
