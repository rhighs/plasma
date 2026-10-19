export * as ConfigLspPlugin from "./lsp.js"

import { define } from "@supercode/plugin/effect/plugin"
import { Effect } from "effect"
import { Config } from "../../config.js"
import { Lsp } from "../../lsp.js"
import { ConfigEntryObserver } from "./entry-observer.js"

export const Plugin = define({
  id: "supercode.config.lsp",
  effect: Effect.fn(function* (ctx) {
    const config = yield* Config.Service
    const lsp = yield* Lsp.Service
    const loaded = yield* ConfigEntryObserver.observe(config, ctx.event, lsp.reload())

    yield* lsp.transform((editor) => {
      const configured = Config.latest(loaded.entries, "lsp")
      if (!configured || configured === true) return
      Object.entries(configured).forEach(([name, entry]) => {
        if (!("command" in entry) || entry.disabled || !entry.extensions) return editor.remove(name)
        editor.set({
          name,
          command: entry.command,
          extensions: entry.extensions,
          env: entry.env,
          initialization: entry.initialization,
        })
      })
    })
  }),
})
