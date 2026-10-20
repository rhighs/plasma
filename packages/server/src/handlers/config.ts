import { Config } from "@supercode/core/config"
import { HarnessConfig } from "@supercode/core/harness/config"
import { ShellSelect } from "@supercode/core/shell/select"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { ConfigGlobalInvalidError, ConfigInvalidError } from "@supercode/protocol/errors"

export const ConfigHandler = HttpApiBuilder.group(Api, "server.config", (handlers) =>
  handlers
    .handle("config.get", () =>
      Config.Service.use((config) =>
        config.entries().pipe(Effect.map((entries) => entries.map(HarnessConfig.redactEntry))),
      ),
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
