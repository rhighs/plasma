export * as Presentation from "./presentation.js"

import { Presentation as PresentationSchema } from "@supercode/schema/presentation"
import { Context, DateTime, Effect, Layer, Option, Schema, Semaphore } from "effect"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { KV } from "./kv.js"
import { Session } from "./session.js"
import type { SessionSchema } from "./session/schema.js"

export type Descriptor = PresentationSchema.Descriptor
export type ActInput = PresentationSchema.ActInput
export type Outcome = PresentationSchema.Outcome

export interface Interface {
  readonly describe: (sessionID: SessionSchema.ID) => Effect.Effect<Descriptor, Session.NotFoundError>
  readonly act: (sessionID: SessionSchema.ID, input: ActInput) => Effect.Effect<Outcome, Session.NotFoundError>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/Presentation") {}

const decodeOutcome = Schema.decodeUnknownOption(PresentationSchema.Outcome)
const encodeOutcome = Schema.encodeSync(PresentationSchema.Outcome)

export const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const kv = yield* KV.Service
    const sessions = yield* Session.Service
    const lock = Semaphore.makeUnsafe(1)

    const describe = Effect.fn("Presentation.describe")(function* (sessionID: SessionSchema.ID) {
      const info = yield* sessions.get(sessionID)
      const active = (yield* sessions.active).has(sessionID)
      const diffs = yield* sessions.diff({ sessionID }).pipe(Effect.orElseSucceed(() => []))
      const files = diffs
        .filter((item) => item.file.length > 0)
        .slice(0, PresentationSchema.MAX_FILES)
        .map((item) => ({ path: item.file.slice(0, 512), added: item.additions, removed: item.deletions }))
      const status = active
        ? "pending"
        : info.outcome === "succeeded" || info.outcome === undefined
          ? "completed"
          : "failed"
      const title = active ? "Run in progress" : status === "completed" ? "Run completed" : "Run failed"
      const added = files.reduce((sum, item) => sum + item.added, 0)
      const removed = files.reduce((sum, item) => sum + item.removed, 0)
      const updated = DateTime.toEpochMillis(info.time.updated)
      return {
        id: `${sessionID}:execution`,
        version: PresentationSchema.VERSION,
        sessionID,
        revision: updated,
        card: {
          kind: "execution" as const,
          title,
          status,
          fallback: `${title}. ${files.length} files changed, +${added} -${removed}.`,
          files,
        },
        actions: files.length > 0 ? [{ id: "open_diff" as const, label: "Open diff" }] : [],
        source: { kind: "session" as const, updated },
      } satisfies Descriptor
    })

    const decide = (desc: Descriptor, input: ActInput): Omit<Outcome, "duplicate"> => {
      const reject = (reason: PresentationSchema.Reason) => ({
        status: "rejected" as const,
        reason,
        revision: desc.revision,
      })
      if (input.descriptorID !== desc.id) return reject("unknown_descriptor")
      if (input.version !== desc.version) return reject("unsupported_version")
      if (input.revision !== desc.revision) return reject("stale")
      if (!desc.actions.some((item) => item.id === input.actionID)) return reject("unknown_action")
      return {
        status: "completed",
        revision: desc.revision,
        navigation: { type: "diff", sessionID: desc.sessionID },
      }
    }

    return Service.of({
      describe,
      act: Effect.fn("Presentation.act")(function* (sessionID, input) {
        const desc = yield* describe(sessionID)
        const key = `presentation.action/${sessionID}/${input.descriptorID}/${input.actionID}/${input.clientKey}`
        return yield* lock.withPermits(1)(
          Effect.gen(function* () {
            const recorded = Option.flatMap(Option.fromUndefinedOr(yield* kv.get(key)), decodeOutcome)
            if (Option.isSome(recorded)) return { ...recorded.value, duplicate: true }
            const outcome = { ...decide(desc, input), duplicate: false }
            yield* kv.set(key, encodeOutcome(outcome))
            return outcome
          }),
        )
      }),
    })
  }),
)

export const node = makeGlobalNode({ service: Service, layer, deps: [KV.node, Session.node] })
