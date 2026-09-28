export * as ConfigMcpPlugin from "./mcp.js"

import path from "path"
import { define } from "@supercode/plugin/effect/plugin"
import { Document, type Entry } from "@supercode/schema/config"
import type { ServerConfig } from "@supercode/schema/mcp"
import { Effect, Stream } from "effect"
import { Global } from "@supercode/util/global"
import { Config } from "../../config.js"
import { Mcp } from "../../mcp/index.js"

export const Plugin = define({
  id: "supercode.config.mcp",
  effect: Effect.fn(function* (ctx) {
    yield* register(ctx.event.subscribe())
  }),
})

export const register = Effect.fn("ConfigMCPPlugin.register")(function* (
  events: Stream.Stream<{ readonly type: string }, unknown>,
) {
  const config = yield* Config.Service
  const mcp = yield* Mcp.Service
  const global = yield* Global.Service
  const loaded = { entries: [] as Entry[] }

  yield* events.pipe(
    Stream.filter((event) => event.type === "config.updated"),
    Stream.runForEach(() =>
      config.entries().pipe(
        Effect.tap((entries) => Effect.sync(() => (loaded.entries = entries))),
        Effect.andThen(mcp.reload()),
        Effect.catchCause((cause) => Effect.logError("failed to reload MCP config", { cause })),
      ),
    ),
    Effect.ignore,
    Effect.forkScoped({ startImmediately: true }),
  )

  // Subscribe before the initial load so updates racing it trigger a rebuild.
  loaded.entries = yield* config.entries()
  yield* mcp.transform((editor) => {
    const documents = loaded.entries.filter((entry): entry is Document => entry.type === "document")
    // Global timeout defaults merge in config order; each server can override them.
    const timeout = Object.assign(
      {},
      ...documents.flatMap((entry) => (entry.info.mcp?.timeout ? [entry.info.mcp.timeout] : [])),
    )
    const servers = new Map<string, { server: ServerConfig; global: boolean }>()
    for (const document of documents) {
      // A later project definition of the same name takes the server over as a project server.
      const isGlobal = document.path !== undefined && path.dirname(document.path) === path.resolve(global.config)
      for (const [name, server] of Object.entries(document.info.mcp?.servers ?? {})) {
        servers.set(name, { server, global: isGlobal })
      }
    }
    for (const [name, item] of servers) {
      if (editor.get(name)) continue
      editor.set(name, { ...item.server, timeout: { ...timeout, ...item.server.timeout } }, { global: item.global })
    }
  })
})
