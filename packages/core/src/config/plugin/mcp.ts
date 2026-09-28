export * as ConfigMcpPlugin from "./mcp.js"

import path from "path"
import { define } from "@supercode/plugin/effect/plugin"
import { Document, type Entry } from "@supercode/schema/config"
import type { ServerConfig } from "@supercode/schema/mcp"
import { Effect, Stream } from "effect"
import { Global } from "@supercode/util/global"
import { Config } from "../../config.js"
import { ConfigCompat } from "../compat.js"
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
  const loaded = { entries: [] as Entry[], claude: new Map<string, ServerConfig>() }
  const load = Effect.fnUntraced(function* () {
    loaded.entries = yield* config.entries()
    loaded.claude = ConfigCompat.enabled(loaded.entries, "mcp") ? yield* ConfigCompat.mcp() : new Map()
  })

  yield* events.pipe(
    Stream.filter((event) => event.type === "config.updated"),
    Stream.runForEach(() =>
      load().pipe(
        Effect.andThen(mcp.reload()),
        Effect.catchCause((cause) => Effect.logError("failed to reload MCP config", { cause })),
      ),
    ),
    Effect.ignore,
    Effect.forkScoped({ startImmediately: true }),
  )

  // Subscribe before the initial load so updates racing it trigger a rebuild.
  yield* load()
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
    for (const [name, server] of loaded.claude) {
      if (!servers.has(name)) servers.set(name, { server, global: true })
    }
    for (const [name, item] of servers) {
      if (editor.get(name)) continue
      editor.set(name, { ...item.server, timeout: { ...timeout, ...item.server.timeout } }, { global: item.global })
    }
  })
})
