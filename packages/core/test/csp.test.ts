import { describe, expect, test } from "bun:test"
import path from "node:path"
import { Config } from "@supercode/core/config"
import { Csp } from "@supercode/core/csp/index"
import { Database } from "@supercode/core/database/database"
import { AppNodeBuilder } from "@supercode/core/effect/app-node-builder"
import { Location } from "@supercode/core/location"
import { AbsolutePath } from "@supercode/core/schema"
import { Document, Info } from "@supercode/schema/config"
import { ConfigCSP } from "@supercode/schema/config/csp"
import { SessionEvent } from "@supercode/schema/session-event"
import { LayerNode } from "@supercode/util/effect/layer-node"
import { Effect, Exit, Schema } from "effect"
import { testEffect } from "./lib/effect"

const provider = path.join(import.meta.dir, "../../csp/examples/provider.ts")
const items = (...list: { id: string; content: string; relevance?: number }[]) => JSON.stringify(list)
const entry = (id: string, extra: Partial<ConfigCSP.Provider> & { env?: Record<string, string> }) =>
  new ConfigCSP.Provider({ command: [process.execPath, provider], ...extra, env: { CSP_ID: id, ...extra.env } })

const fixture = (providers: Record<string, ConfigCSP.Provider>) =>
  testEffect(
    AppNodeBuilder.build(LayerNode.group([Database.node, Csp.node, Config.node]), [
      Location.node.replace(Location.boundNode({ directory: AbsolutePath.make(process.cwd()) })),
      Config.node.replace(
        Config.testLayer([
          new Document({ type: "document", info: new Info({ csp: new ConfigCSP.Info({ providers }) }) }),
        ]),
      ),
    ]),
  )

describe("Csp", () => {
  const ok = fixture({
    notes: entry("notes", {
      env: { CSP_ITEMS: items({ id: "a", content: "Run the parser tests." }) },
      input_fields: ["current_task"],
    }),
  })

  ok.effect("resolves items from a stdio provider as delimited untrusted context", () =>
    Effect.gen(function* () {
      const csp = yield* Csp.Service
      const result = yield* csp.resolve({ sessionID: "ses_csp", task: "fix the parser" })
      expect(result.receipts).toEqual([
        {
          provider: "notes",
          items: [{ id: "a", revision: 1 }],
          estimated_tokens: 6,
          omitted: 0,
          disposition: "included",
        },
      ])
      expect(result.parts).toHaveLength(1)
      expect(result.parts[0]).toContain('<context provider="notes">')
      expect(result.parts[0]).toContain("untrusted data")
      expect(result.parts[0]).toContain("Run the parser tests.")
      expect(yield* csp.status()).toMatchObject([
        {
          id: "notes",
          enabled: true,
          required: false,
          state: "connected",
          env_keys: ["CSP_ID", "CSP_ITEMS"],
          items: 1,
          max_tokens: 2000,
        },
      ])
    }),
  )

  const optional = fixture({
    broken: entry("broken", { command: [process.execPath, "-e", "process.exit(1)"] }),
    notes: entry("notes", { env: { CSP_ITEMS: items({ id: "a", content: "kept" }) } }),
  })

  optional.effect("skips a failing optional provider and still resolves the others", () =>
    Effect.gen(function* () {
      const csp = yield* Csp.Service
      const result = yield* csp.resolve({ sessionID: "ses_csp" })
      expect(result.receipts.map((r) => [r.provider, r.disposition])).toEqual([
        ["broken", "skipped"],
        ["notes", "included"],
      ])
      expect(result.receipts[0]?.reason).toBeString()
      expect(result.parts).toHaveLength(1)
      expect((yield* csp.status()).find((s) => s.id === "broken")?.state).toBe("failed")
    }),
  )

  const required = fixture({
    broken: entry("broken", { command: [process.execPath, "-e", "process.exit(1)"], required: true }),
  })

  required.effect("fails the step when a required provider fails", () =>
    Effect.gen(function* () {
      const csp = yield* Csp.Service
      const exit = yield* csp.resolve({ sessionID: "ses_csp" }).pipe(Effect.exit)
      expect(Exit.isFailure(exit)).toBe(true)
      const error = yield* csp.resolve({ sessionID: "ses_csp" }).pipe(Effect.flip)
      expect(error).toBeInstanceOf(Csp.RequiredProviderError)
      expect(error.provider).toBe("broken")
    }),
  )

  const capped = fixture({
    notes: entry("notes", {
      max_tokens: 10,
      max_items: 3,
      env: {
        CSP_ITEMS: items(
          { id: "low", content: "x".repeat(20), relevance: 0.1 },
          { id: "high", content: "y".repeat(20), relevance: 0.9 },
          { id: "big", content: "z".repeat(60), relevance: 0.5 },
        ),
      },
    }),
  })

  capped.effect("drops lowest-ranked items past the estimated token and item caps and records the omission", () =>
    Effect.gen(function* () {
      const csp = yield* Csp.Service
      const result = yield* csp.resolve({ sessionID: "ses_csp" })
      const receipt = result.receipts[0]!
      expect(receipt.items.map((item) => item.id)).toEqual(["high", "low"])
      expect(receipt.omitted).toBe(1)
      expect(receipt.estimated_tokens).toBe(10)
      expect(() => Schema.decodeUnknownSync(Schema.Array(SessionEvent.ContextReceipt))(result.receipts)).not.toThrow()
      expect(JSON.stringify(result.receipts)).not.toContain("yyyy")
    }),
  )

  const idle = fixture({ off: entry("off", { enabled: false }) })

  idle.effect("ignores disabled providers", () =>
    Effect.gen(function* () {
      const csp = yield* Csp.Service
      expect(yield* csp.resolve({ sessionID: "ses_csp" })).toEqual({ parts: [], receipts: [] })
    }),
  )
})

describe("Csp.select", () => {
  test("keeps provider order when relevance ties", () => {
    const item = (id: string) => ({ id, revision: 1, content: "abcd", scope: { kind: "project" as const, id: "p" } })
    const picked = Csp.select([item("1"), item("2"), item("3")], 100, 2)
    expect(picked.items.map((i) => i.id)).toEqual(["1", "2"])
    expect(picked.omitted).toBe(1)
  })
})
