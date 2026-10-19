export * as AgentSettings from "./agent-settings.js"

import { AgentSettings } from "@supercode/schema/agent-settings"
import type { SessionID } from "@supercode/schema/session-id"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { Context, Effect, Layer, Option, Schema } from "effect"
import { Bus } from "./bus.js"
import { Config } from "./config.js"

export type Json = Schema.Json

export type Entry = {
  readonly key: string
  readonly description: string
  readonly writable: boolean
  readonly apply: AgentSettings.Apply
  readonly schema: Schema.Decoder<Json>
}

export type Layers = Readonly<Partial<Record<AgentSettings.Scope, Json>>>

export type Setting = {
  readonly key: string
  readonly description: string
  readonly writable: boolean
  readonly apply: AgentSettings.Apply
  readonly value?: Json
  readonly scope: AgentSettings.Scope | "default"
  readonly layers: Layers
}

export type View = { readonly revision: number; readonly settings: ReadonlyArray<Setting> }

export type Change = {
  readonly key: string
  readonly before?: Json
  readonly after?: Json
  readonly apply: AgentSettings.Apply
}

export type Rejection = {
  readonly key: string
  readonly reason: "unknown" | "forbidden" | "read-only" | "invalid"
}

export type Result =
  | { readonly type: "applied"; readonly revision: number; readonly changes: ReadonlyArray<Change> }
  | { readonly type: "stale"; readonly revision: number }
  | { readonly type: "rejected"; readonly revision: number; readonly errors: ReadonlyArray<Rejection> }

export interface Interface {
  readonly read: (sessionID: SessionID) => Effect.Effect<View>
  readonly value: (sessionID: SessionID, key: string) => Effect.Effect<Json | undefined>
  readonly patch: (
    sessionID: SessionID,
    input: { readonly expected: number; readonly set: Readonly<Record<string, Json | null>> },
  ) => Effect.Effect<Result>
  readonly rollback: (sessionID: SessionID, expected: number) => Effect.Effect<Result>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/AgentSettings") {}

export const catalog: ReadonlyArray<Entry> = [
  {
    key: "prompt_suggestion",
    description: "Suggest the next prompt after each assistant reply",
    writable: true,
    apply: "next-turn",
    schema: Schema.Boolean,
  },
  {
    key: "model",
    description: "Default model selection",
    writable: false,
    apply: "next-turn",
    schema: Schema.Json,
  },
  {
    key: "default_agent",
    description: "Default agent",
    writable: false,
    apply: "next-turn",
    schema: Schema.Json,
  },
]

const forbidden = /permission|credential|secret|token|auth|key$|mcp|plugin|shell|network|command|provider|sandbox/i

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const config = yield* Config.Service
    const global = yield* Global.Service

    type Sess = {
      rev: number
      values: Record<string, Json>
      history: Array<{ values: Record<string, Json>; keys: string[] }>
    }
    const sessions = new Map<SessionID, Sess>()
    const state = { configRev: 0, snapshot: "{}" }

    const sess = (id: SessionID) => {
      const found = sessions.get(id)
      if (found) return found
      const created: Sess = { rev: 0, values: {}, history: [] }
      sessions.set(id, created)
      return created
    }

    const configLayers = Effect.fn("AgentSettings.configLayers")(function* () {
      const entries = yield* config.entries()
      const out: Record<string, { user?: Json; project?: Json }> = {}
      const top: Record<string, "user" | "project"> = {}
      for (const doc of entries) {
        if (doc.type !== "document") continue
        const scope = doc.path && !FSUtil.contains(global.config, doc.path) ? "project" : "user"
        for (const item of catalog) {
          const val = (doc.info as Record<string, unknown>)[item.key]
          if (val === undefined) continue
          const decoded = Schema.decodeUnknownOption(Schema.Json)(val)
          if (Option.isNone(decoded)) continue
          out[item.key] = { ...out[item.key], [scope]: decoded.value }
          top[item.key] = scope
        }
      }
      const snapshot = JSON.stringify({ out, top })
      if (snapshot !== state.snapshot) {
        state.snapshot = snapshot
        state.configRev += 1
      }
      return { out, top }
    })

    const view = Effect.fn("AgentSettings.view")(function* (sessionID: SessionID) {
      const cfg = yield* configLayers()
      const s = sess(sessionID)
      const settings = catalog.map((item): Setting => {
        const layers: Record<string, Json> = { ...cfg.out[item.key] }
        if (item.key in s.values) layers.session = s.values[item.key]
        const scope = item.key in s.values ? "session" : cfg.top[item.key]
        return {
          key: item.key,
          description: item.description,
          writable: item.writable,
          apply: item.apply,
          ...(scope ? { value: layers[scope] } : {}),
          scope: scope ?? "default",
          layers,
        }
      })
      return { revision: state.configRev + s.rev, settings } satisfies View
    })

    const publish = (sessionID: SessionID, revision: number, keys: string[], cause: AgentSettings.Cause) =>
      bus.publish(AgentSettings.Event.Updated, { sessionID, revision, keys, cause }).pipe(Effect.asVoid)

    const changesOf = (before: View, after: View, keys: string[]): Change[] =>
      keys.flatMap((key) => {
        const a = before.settings.find((item) => item.key === key)
        const b = after.settings.find((item) => item.key === key)
        if (!a || !b || JSON.stringify(a.value) === JSON.stringify(b.value)) return []
        return [
          {
            key,
            ...(a.value !== undefined ? { before: a.value } : {}),
            ...(b.value !== undefined ? { after: b.value } : {}),
            apply: b.apply,
          },
        ]
      })

    return Service.of({
      read: view,
      value: Effect.fn("AgentSettings.value")(function* (sessionID, key) {
        return (yield* view(sessionID)).settings.find((item) => item.key === key)?.value
      }),
      patch: Effect.fn("AgentSettings.patch")(function* (sessionID, input) {
        const before = yield* view(sessionID)
        if (input.expected !== before.revision) return { type: "stale", revision: before.revision } as const
        const errors = Object.entries(input.set).flatMap(([key, val]): Rejection[] => {
          const item = catalog.find((candidate) => candidate.key === key)
          if (!item) return [{ key, reason: forbidden.test(key) ? "forbidden" : "unknown" }]
          if (!item.writable) return [{ key, reason: "read-only" }]
          if (val !== null && Option.isNone(Schema.decodeUnknownOption(item.schema)(val)))
            return [{ key, reason: "invalid" }]
          return []
        })
        if (errors.length > 0) return { type: "rejected", revision: before.revision, errors } as const
        const s = sess(sessionID)
        const prev = { ...s.values }
        const next = { ...s.values }
        for (const [key, val] of Object.entries(input.set)) {
          if (val === null) delete next[key]
          else next[key] = val
        }
        const keys = Object.keys(input.set).filter((key) => JSON.stringify(prev[key]) !== JSON.stringify(next[key]))
        if (keys.length === 0) return { type: "applied", revision: before.revision, changes: [] } as const
        s.values = next
        s.rev += 1
        s.history.push({ values: prev, keys })
        const after = yield* view(sessionID)
        yield* publish(sessionID, after.revision, keys, "patch")
        return { type: "applied", revision: after.revision, changes: changesOf(before, after, keys) } as const
      }),
      rollback: Effect.fn("AgentSettings.rollback")(function* (sessionID, expected) {
        const before = yield* view(sessionID)
        if (expected !== before.revision) return { type: "stale", revision: before.revision } as const
        const s = sess(sessionID)
        const last = s.history.pop()
        if (!last) return { type: "applied", revision: before.revision, changes: [] } as const
        s.values = last.values
        s.rev += 1
        const after = yield* view(sessionID)
        yield* publish(sessionID, after.revision, last.keys, "rollback")
        return { type: "applied", revision: after.revision, changes: changesOf(before, after, last.keys) } as const
      }),
    })
  }),
)

export const node = makeLocationNode({ service: Service, layer, deps: [Bus.node, Config.node, Global.node] })
