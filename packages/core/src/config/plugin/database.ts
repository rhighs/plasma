export * as ConfigDatabasePlugin from "./database.js"

import { define } from "@plasma/plugin/effect/plugin"
import { Effect } from "effect"
import { Config } from "../../config.js"
import { DatabaseRetention } from "../../database/retention.js"
import { ConfigEntryObserver } from "./entry-observer.js"

const MIB = 1024 * 1024

export const Plugin = define({
  id: "plasma.config.database",
  effect: Effect.fn(function* (ctx) {
    const config = yield* Config.Service
    const retention = yield* DatabaseRetention.Service
    const loaded = yield* ConfigEntryObserver.observe(config, ctx.event, retention.reload())
    const configured = Config.latest(loaded.entries, "database")
    yield* retention.transform((editor) => {
      const current = Config.latest(loaded.entries, "database")
      if (!current) return
      editor.configure({
        ...(current.retention_days === undefined ? {} : { retentionDays: current.retention_days }),
        ...(current.keep_recent_runs === undefined ? {} : { keepRecentRuns: current.keep_recent_runs }),
        ...(current.size_warning_mb === undefined ? {} : { sizeWarningBytes: current.size_warning_mb * MIB }),
      })
    })
    // The hourly pass picks up later config edits; an explicit block also applies at startup, before it.
    if (configured) yield* retention.maintain()
  }),
})
