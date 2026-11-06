import { describe, expect, test } from "bun:test"
import { existsSync, readFileSync, rmSync } from "node:fs"
import os from "node:os"
import path from "node:path"
import { Bus } from "@plasma/core/bus"
import { Config } from "@plasma/core/config"
import { Aclp } from "@plasma/core/aclp/index"
import { Database } from "@plasma/core/database/database"
import { AppNodeBuilder } from "@plasma/core/effect/app-node-builder"
import { Location } from "@plasma/core/location"
import { AbsolutePath } from "@plasma/core/schema"
import { Document, Info } from "@plasma/schema/config"
import { ConfigACLP } from "@plasma/schema/config/aclp"
import { SessionEvent } from "@plasma/schema/session-event"
import { SessionID } from "@plasma/schema/session-id"
import { SessionMessage } from "@plasma/schema/session-message"
import { LayerNode } from "@plasma/util/effect/layer-node"
import { Effect, Exit, Fiber, Schema } from "effect"
import { testEffect } from "./lib/effect"

const provider = path.join(import.meta.dir, "../../aclp/examples/provider.ts")
const items = (...list: { id: string; content: string; relevance?: number }[]) => JSON.stringify(list)
const entry = (id: string, extra: Partial<ConfigACLP.Provider> & { env?: Record<string, string> }) =>
  new ConfigACLP.Provider({ command: [process.execPath, provider], ...extra, env: { ACLP_ID: id, ...extra.env } })

const log = (name: string) => {
  const file = path.join(os.tmpdir(), `aclp-receipts-${process.pid}-${name}.jsonl`)
  rmSync(file, { force: true })
  return file
}
const received = (file: string, count: number) =>
  Effect.promise(async () => {
    const read = () => (existsSync(file) ? readFileSync(file, "utf8").trim().split("\n").filter(Boolean) : [])
    for (let i = 0; i < 200 && read().length < count; i++) await Bun.sleep(10)
    return read().map((line) => JSON.parse(line))
  })

const fixture = (providers: Record<string, ConfigACLP.Provider>) =>
  testEffect(
    AppNodeBuilder.build(LayerNode.group([Database.node, Bus.node, Aclp.node, Config.node]), [
      Location.node.replace(Location.boundNode({ directory: AbsolutePath.make(process.cwd()) })),
      Config.node.replace(
        Config.testLayer([
          new Document({ type: "document", info: new Info({ aclp: new ConfigACLP.Info({ providers }) }) }),
        ]),
      ),
    ]),
  )

describe("Aclp", () => {
  const okLog = log("ok")
  const ok = fixture({
    notes: entry("notes", {
      env: { ACLP_ITEMS: items({ id: "a", content: "Run the parser tests." }), ACLP_RECEIPTS: okLog },
      input_fields: ["current_task"],
    }),
  })

  ok.effect("resolves items from a stdio provider as delimited untrusted context", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_aclp", task: "fix the parser" })
      const snapshot = yield* result.fresh()
      expect(snapshot.receipts).toEqual([
        {
          provider: "notes",
          items: [{ id: "a" }],
          estimated_tokens: 6,
          omitted: 0,
          disposition: "included",
        },
      ])
      expect(snapshot.parts).toHaveLength(1)
      expect(snapshot.parts[0]).toContain('<context provider="notes">')
      expect(snapshot.parts[0]).toContain("untrusted data")
      expect(snapshot.parts[0]).toContain("Run the parser tests.")
      expect(yield* aclp.status()).toMatchObject([
        {
          id: "notes",
          enabled: true,
          required: false,
          state: "connected",
          env_keys: ["ACLP_ID", "ACLP_ITEMS", "ACLP_RECEIPTS"],
          items: 1,
          max_tokens: 2000,
        },
      ])
      yield* result.settle("dispatched")
      expect(yield* received(okLog, 1)).toMatchObject([
        { session_id: "ses_aclp", outcome: "dispatched", items: [{ id: "a", status: "included" }] },
      ])
    }),
  )

  const emptyLog = log("empty")
  const empty = fixture({ notes: entry("notes", { env: { ACLP_RECEIPTS: emptyLog } }) })

  empty.effect("reports no_context when a dispatched attempt carried nothing from the provider", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_aclp" })
      expect((yield* result.fresh()).receipts.map((r) => r.disposition)).toEqual(["empty"])
      yield* result.settle("dispatched")
      expect(yield* received(emptyLog, 1)).toMatchObject([{ outcome: "no_context", items: [] }])
    }),
  )

  const optional = fixture({
    broken: entry("broken", { command: [process.execPath, "-e", "process.exit(1)"] }),
    notes: entry("notes", { env: { ACLP_ITEMS: items({ id: "a", content: "kept" }) } }),
  })

  optional.effect("skips a failing optional provider and still resolves the others", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* (yield* aclp.resolve({ sessionID: "ses_aclp" })).fresh()
      expect(result.receipts.map((r) => [r.provider, r.disposition])).toEqual([
        ["broken", "skipped"],
        ["notes", "included"],
      ])
      expect(result.receipts[0]?.reason).toBeString()
      expect(result.parts).toHaveLength(1)
      expect((yield* aclp.status()).find((s) => s.id === "broken")?.state).toBe("failed")
    }),
  )

  const required = fixture({
    broken: entry("broken", { command: [process.execPath, "-e", "process.exit(1)"], required: true }),
  })

  required.effect("fails the step when a required provider fails", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const exit = yield* aclp.resolve({ sessionID: "ses_aclp" }).pipe(Effect.exit)
      expect(Exit.isFailure(exit)).toBe(true)
      const error = yield* aclp.resolve({ sessionID: "ses_aclp" }).pipe(Effect.flip)
      expect(error).toBeInstanceOf(Aclp.RequiredProviderError)
      expect(error.provider).toBe("broken")
    }),
  )

  const cappedLog = log("capped")
  const capped = fixture({
    notes: entry("notes", {
      max_tokens: 10,
      max_items: 3,
      env: {
        ACLP_RECEIPTS: cappedLog,
        ACLP_ITEMS: items(
          { id: "low", content: "x".repeat(20), relevance: 0.1 },
          { id: "high", content: "y".repeat(20), relevance: 0.9 },
          { id: "big", content: "z".repeat(60), relevance: 0.5 },
        ),
      },
    }),
  })

  capped.effect("drops lowest-ranked items past the estimated token and item caps and records the omission", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_aclp" })
      const { receipts } = yield* result.fresh()
      const receipt = receipts[0]!
      expect(receipt.items.map((item) => item.id)).toEqual(["high", "low"])
      expect(receipt.omitted).toBe(1)
      expect(receipt.estimated_tokens).toBe(10)
      expect(() => Schema.decodeUnknownSync(Schema.Array(SessionEvent.ContextReceipt))(receipts)).not.toThrow()
      expect(JSON.stringify(receipts)).not.toContain("yyyy")
      yield* result.settle("unknown")
      const [sent] = yield* received(cappedLog, 1)
      expect(sent.outcome).toBe("unknown")
      expect(sent.items).toEqual([
        { id: "high", status: "unknown" },
        { id: "low", status: "unknown" },
        { id: "big", status: "omitted", reason: "budget" },
      ])
      expect(JSON.stringify(sent)).not.toContain("yyyy")
    }),
  )

  const abortedLog = log("aborted")
  const aborted = fixture({
    notes: entry("notes", { env: { ACLP_ITEMS: items({ id: "a", content: "kept" }), ACLP_RECEIPTS: abortedLog } }),
  })

  aborted.effect("reports selected items as omitted when the attempt never reached the model", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_aclp" })
      yield* result.settle("aborted")
      expect(yield* received(abortedLog, 1)).toMatchObject([
        { outcome: "aborted", items: [{ id: "a", status: "omitted", reason: "aborted" }] },
      ])
    }),
  )

  const fastLog = log("interrupt-fast")
  const fastResolves = log("interrupt-fast-resolves")
  const slowLog = log("interrupt-slow")
  const interrupted = fixture({
    fast: entry("fast", {
      env: { ACLP_ITEMS: items({ id: "a", content: "kept" }), ACLP_RECEIPTS: fastLog, ACLP_RESOLVES: fastResolves },
    }),
    slow: entry("slow", {
      env: { ACLP_ITEMS: items({ id: "b", content: "late" }), ACLP_RECEIPTS: slowLog, ACLP_DELAY_MS: "1000" },
    }),
  })

  interrupted.effect("settles every issued resolve exactly once when interrupted mid-resolve", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const fiber = yield* aclp.resolve({ sessionID: "ses_aclp" }).pipe(Effect.forkChild({ startImmediately: true }))
      yield* received(fastResolves, 1)
      yield* Effect.promise(() => Bun.sleep(100))
      yield* Fiber.interrupt(fiber)
      const fast = yield* received(fastLog, 2)
      const slow = yield* received(slowLog, 2)
      expect(fast).toHaveLength(1)
      expect(fast[0]).toMatchObject({ outcome: "aborted", items: [{ id: "a", status: "omitted", reason: "aborted" }] })
      expect(slow).toHaveLength(1)
      expect(slow[0]).toMatchObject({ outcome: "aborted", items: [] })
    }),
  )

  const idle = fixture({ off: entry("off", { enabled: false }) })

  idle.effect("ignores disabled providers", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      expect(yield* (yield* aclp.resolve({ sessionID: "ses_aclp" })).fresh()).toEqual({ parts: [], receipts: [] })
    }),
  )
})

const here = { location: { directory: AbsolutePath.make(process.cwd()) } }

const activity = (sessionID: SessionID) =>
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const assistantMessageID = SessionMessage.ID.create()
    const inboxID = SessionMessage.ID.create()
    const call = { sessionID, assistantMessageID, id: "call-1" }
    const published = [
      yield* bus.publish(
        SessionEvent.InboxEnqueued,
        { sessionID, inboxID, item: { type: "user", payload: { text: "fix the parser" }, delivery: "queue" } },
        here,
      ),
      yield* bus.publish(SessionEvent.InboxDelivered, { sessionID, inboxID }, here),
      yield* bus.publish(SessionEvent.Tool.Input.Started, { ...call, name: "edit" }, here),
      yield* bus.publish(SessionEvent.Tool.Called, { ...call, input: { path: "a.ts" }, executed: true }, here),
      yield* bus.publish(
        SessionEvent.Tool.Success,
        { ...call, content: [{ type: "text", text: "secret result" }], executed: true },
        here,
      ),
    ]
    return published.map((event) => event.durable.seq)
  })

describe("Aclp events and changes", () => {
  const eventsLog = log("events")
  const offersLog = log("events-offers")
  const resolvesLog = log("events-resolves")
  const narrow = fixture({
    notes: entry("notes", {
      events: ["message.received", "tool.started", "tool.completed"],
      input_fields: ["tool_name"],
      env: {
        ACLP_PROFILES: "events-v1,changes-v1",
        ACLP_EVENTS: eventsLog,
        ACLP_OFFERS: offersLog,
        ACLP_RESOLVES: resolvesLog,
      },
    }),
  })

  narrow.effect("sends granted events with durable ids and only the granted fields", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const sessionID = SessionID.make("ses_events")
      const seqs = yield* activity(sessionID)
      const result = yield* aclp.resolve({ sessionID })
      yield* result.settle("unknown")
      const [request] = yield* received(resolvesLog, 1)
      const events = (yield* received(eventsLog, 3)).map((params) => params.event)
      expect(events).toEqual([
        {
          event_id: `ses_events:${seqs[1]}`,
          session_id: "ses_events",
          sequence: seqs[1]! + 1,
          type: "message.received",
          data: {},
          truncations: [],
        },
        {
          event_id: `ses_events:${seqs[3]}`,
          session_id: "ses_events",
          sequence: seqs[3]! + 1,
          type: "tool.started",
          tool_call_id: "call-1",
          data: { tool_name: "edit" },
          truncations: [],
        },
        {
          event_id: `ses_events:${seqs[4]}`,
          session_id: "ses_events",
          sequence: seqs[4]! + 1,
          type: "tool.completed",
          tool_call_id: "call-1",
          data: { tool_name: "edit", outcome: "success" },
          truncations: [],
        },
      ])
      const [offer] = yield* received(offersLog, 1)
      expect(offer.capabilities.profiles).toEqual(["changes-v1", "events-v1"])
      expect(offer.grants.events).toEqual(["message.received", "tool.started", "tool.completed"])
      expect(offer.env).toEqual(expect.arrayContaining(["PATH", "HOME"]))
      expect(request.cause_event_ids).toEqual(events.map((event) => event.event_id))
      expect(request.generation).toBe(0)
      expect((yield* aclp.status())[0]).toMatchObject({
        events: ["message.received", "tool.started", "tool.completed"],
        input_fields: ["tool_name"],
        profiles: ["changes-v1", "events-v1"],
      })
    }),
  )

  const quietEvents = log("quiet-events")
  const quietOffers = log("quiet-offers")
  const quiet = fixture({
    notes: entry("notes", {
      input_fields: ["tool_name", "message_text"],
      env: { ACLP_PROFILES: "events-v1,changes-v1", ACLP_EVENTS: quietEvents, ACLP_OFFERS: quietOffers },
    }),
  })

  quiet.effect("sends no events to a provider without events and does not offer events-v1", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const sessionID = SessionID.make("ses_quiet")
      yield* activity(sessionID)
      yield* aclp.resolve({ sessionID })
      const [offer] = yield* received(quietOffers, 1)
      expect(offer.capabilities.profiles).toEqual(["changes-v1"])
      expect(offer.grants.events).toEqual([])
      yield* Effect.promise(() => Bun.sleep(100))
      expect(existsSync(quietEvents)).toBe(false)
    }),
  )

  const duringLog = log("during")
  const duringResolves = log("during-resolves")
  const during = fixture({
    notes: entry("notes", {
      required: true,
      env: {
        ACLP_ITEMS: items({ id: "a", content: "old" }),
        ACLP_PROFILES: "changes-v1",
        ACLP_CHANGE: "during",
        ACLP_RECEIPTS: duringLog,
        ACLP_RESOLVES: duringResolves,
      },
    }),
  })

  during.effect("aborts a resolve changed in flight and resolves again at the new generation", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_change" })
      const snapshot = yield* result.fresh()
      expect(snapshot.parts).toHaveLength(1)
      expect(snapshot.receipts).toMatchObject([{ provider: "notes", disposition: "included" }])
      expect((yield* aclp.status())[0]).toMatchObject({ state: "connected" })
      expect((yield* aclp.status())[0]?.error).toBeUndefined()
      yield* result.settle("dispatched")
      expect((yield* received(duringLog, 2)).map((r) => r.outcome)).toEqual(["aborted", "dispatched"])
      expect((yield* received(duringResolves, 2)).map((request) => request.generation)).toEqual([0, 1])
    }),
  )

  const churn = fixture({
    notes: entry("notes", {
      env: { ACLP_ITEMS: items({ id: "a", content: "old" }), ACLP_PROFILES: "changes-v1", ACLP_CHANGE: "always" },
    }),
  })

  churn.effect("skips a provider still changing after one retry without marking it failed", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const snapshot = yield* (yield* aclp.resolve({ sessionID: "ses_churn" })).fresh()
      expect(snapshot).toEqual({
        parts: [],
        receipts: [
          { provider: "notes", items: [], estimated_tokens: 0, omitted: 0, disposition: "skipped", reason: "stale" },
        ],
      })
      expect((yield* aclp.status())[0]?.state).toBe("connected")
    }),
  )

  const gateLog = log("gate")
  const gateResolves = log("gate-resolves")
  const gate = fixture({
    notes: entry("notes", {
      required: true,
      env: {
        ACLP_ITEMS: items({ id: "a", content: "old" }),
        ACLP_PROFILES: "changes-v1",
        ACLP_CHANGE: "after",
        ACLP_RECEIPTS: gateLog,
        ACLP_RESOLVES: gateResolves,
      },
    }),
  })

  gate.effect("re-resolves a part changed before dispatch and settles the old one aborted", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const result = yield* aclp.resolve({ sessionID: "ses_gate" })
      const first = yield* result.fresh()
      expect(first.parts).toHaveLength(1)
      let next = yield* result.fresh()
      for (let i = 0; i < 200 && next === first; i++) {
        yield* Effect.promise(() => Bun.sleep(10))
        next = yield* result.fresh()
      }
      expect(next).not.toBe(first)
      expect(next.parts).toEqual(first.parts)
      expect(next.receipts).toMatchObject([{ provider: "notes", disposition: "included" }])
      expect(yield* result.fresh()).toBe(next)
      yield* result.settle("dispatched")
      const sent = yield* received(gateLog, 2)
      expect(sent.map((r) => r.outcome)).toEqual(["aborted", "dispatched"])
      expect(sent[0].items).toEqual([{ id: "a", status: "omitted", reason: "aborted" }])
      expect((yield* received(gateResolves, 2)).map((request) => request.generation)).toEqual([0, 1])
    }),
  )

  const fullEvents = log("full-events")
  const fullResolves = log("full-resolves")
  const full = fixture({
    notes: entry("notes", {
      events: ["message.received"],
      env: { ACLP_PROFILES: "events-v1", ACLP_DELAY_MS: "300", ACLP_EVENTS: fullEvents, ACLP_RESOLVES: fullResolves },
    }),
  })

  full.effect("keeps cause ids when a resolve is never issued", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const sessionID = SessionID.make("ses_full")
      const seqs = yield* activity(sessionID)
      yield* received(fullEvents, 1)
      const fill = yield* Effect.forEach(
        Array.from({ length: 34 }, (_, i) => `ses_fill_${i}`),
        (id) => aclp.resolve({ sessionID: id }).pipe(Effect.forkChild({ startImmediately: true })),
      )
      yield* Effect.promise(() => Bun.sleep(50))
      const refused = yield* (yield* aclp.resolve({ sessionID })).fresh()
      expect(refused.receipts).toMatchObject([{ disposition: "skipped", reason: "pending_limit" }])
      yield* Fiber.interruptAll(fill)
      yield* aclp.resolve({ sessionID })
      const requests = yield* Effect.promise(async () => {
        for (let i = 0; i < 200; i++) {
          const found = (await Effect.runPromise(received(fullResolves, 1))).filter((r) => r.session_id === "ses_full")
          if (found.length > 0) return found
          await Bun.sleep(10)
        }
        return []
      })
      expect(requests.map((r) => r.cause_event_ids)).toEqual([[`ses_full:${seqs[1]}`]])
    }),
  )

  const goneResolves = log("gone-resolves")
  const gone = fixture({
    notes: entry("notes", {
      events: ["message.received"],
      env: { ACLP_INIT_DELAY_MS: "300", ACLP_PROFILES: "events-v1", ACLP_RESOLVES: goneResolves },
    }),
  })

  gone.effect("forgets a deleted session after its pending sends settle", () =>
    Effect.gen(function* () {
      const aclp = yield* Aclp.Service
      const bus = yield* Bus.Service
      const sessionID = SessionID.make("ses_gone")
      yield* activity(sessionID)
      yield* bus.publish(SessionEvent.Deleted, { sessionID }, here)
      yield* Effect.promise(() => Bun.sleep(600))
      yield* aclp.resolve({ sessionID })
      const [request] = yield* received(goneResolves, 1)
      expect(request.cause_event_ids).toEqual([])
    }),
  )
})

describe("Aclp.project", () => {
  const mapped = {
    type: "tool.completed" as const,
    sessionID: "ses_p",
    seq: 4,
    call: "c",
    outcome: "failure" as const,
    data: { tool_name: "bash", tool_arguments: { command: "x".repeat(70_000) }, message_text: "hi" },
  }

  test("derives the event id and sequence from the durable position", () => {
    expect(Aclp.project(mapped, [])).toEqual(Aclp.project(mapped, []))
    expect(Aclp.project(mapped, [])).toMatchObject({ eventId: "ses_p:4", sequence: 5, data: { outcome: "failure" } })
  })

  test("caps tool arguments at 64 KiB with a truncation entry", () => {
    const event = Aclp.project(mapped, ["tool_name", "tool_arguments"])
    expect(event.data).toEqual({ toolName: "bash", outcome: "failure" })
    expect(event.truncations).toEqual([{ field: "tool_arguments", reason: "byte_limit" }])
    const small = Aclp.project({ ...mapped, data: { tool_arguments: { command: "ls" } } }, ["tool_arguments"])
    expect(small).toMatchObject({ data: { toolArguments: { command: "ls" } }, truncations: [] })
  })
})

describe("Aclp.select", () => {
  test("keeps provider order when relevance ties", () => {
    const item = (id: string) => ({ id, content: "abcd", scope: { kind: "project" as const, id: "p" } })
    const picked = Aclp.select([item("1"), item("2"), item("3")], 100, 2)
    expect(picked.items.map((i) => i.id)).toEqual(["1", "2"])
    expect(picked.omitted).toBe(1)
  })
})
