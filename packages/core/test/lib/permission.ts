import { Permission } from "@supercode/core/permission"
import { PluginHooks } from "@supercode/core/plugin/hooks"
import type { PermissionEvaluation } from "@supercode/plugin/effect/permission"
import { Effect, Layer } from "effect"

export const permissionLayer = (overrides: Partial<Permission.Interface> = {}) =>
  Layer.mock(Permission.Service, { close: Effect.void, ...overrides })

export const askFor = (match: (event: PermissionEvaluation) => boolean = () => true) =>
  Effect.gen(function* () {
    const hooks = yield* PluginHooks.Service
    yield* hooks.register("permission", "evaluate", (event) =>
      Effect.sync(() => {
        if (match(event)) event.effect = "ask"
      }),
    )
  })
