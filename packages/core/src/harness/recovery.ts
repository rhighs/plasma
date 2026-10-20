export * as HarnessRecovery from "./recovery.js"

import { eq } from "drizzle-orm"
import { Context, Effect, Layer } from "effect"
import { Harness } from "@supercode/schema/harness"
import { makeGlobalNode } from "@supercode/util/effect/app-node"
import { Bus } from "../bus.js"
import { Database } from "../database/database.js"
import { HarnessProjector } from "./projector.js"
import { HarnessInteractionTable, HarnessLaunchTable } from "./sql.js"

const SERVER_RESTART_REASON = "Server restarted before the harness launch reached a terminal state."

export interface Interface {
  /**
   * Marks durable launches left active by a previous server process. This is
   * intentionally a state transition only: it never adopts or replays a child
   * process or provider request.
   */
  readonly sweep: Effect.Effect<void>
}

/**
 * The managed server invokes this at boot before accepting harness commands.
 * Repeating the sweep is safe because the projector changes each selected
 * launch out of the only recoverable `active` state in the same publication.
 */
export class Service extends Context.Service<Service, Interface>()("@supercode/HarnessRecovery") {}

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const bus = yield* Bus.Service
    const db = (yield* Database.Service).db
    const sweep = Effect.gen(function* () {
      // At boot no former provider process has a live server-owned control
      // capability, so every persisted pending interaction is stale. Cancel it
      // before moving active launches to recovery-required: that preserves the
      // terminal/recovery lifecycle in the snapshot while retaining a durable
      // explanation for why the interaction cannot be answered later.
      const pending = yield* db
        .select({ sessionID: HarnessInteractionTable.session_id, interactionID: HarnessInteractionTable.id })
        .from(HarnessInteractionTable)
        .where(eq(HarnessInteractionTable.status, "pending"))
        .all()
        .pipe(Effect.orDie)
      yield* Effect.forEach(
        pending,
        (interaction) =>
          bus
            .publish(Harness.Event.Interaction.Cancelled, {
              sessionID: interaction.sessionID,
              interactionID: interaction.interactionID,
            })
            .pipe(Effect.asVoid),
        { concurrency: 1, discard: true },
      )
      const active = yield* db
        .select({ sessionID: HarnessLaunchTable.session_id, launchID: HarnessLaunchTable.id })
        .from(HarnessLaunchTable)
        .where(eq(HarnessLaunchTable.status, "active"))
        .all()
        .pipe(Effect.orDie)
      yield* Effect.forEach(
        active,
        (launch) =>
          bus
            .publish(Harness.Event.Launch.RecoveryRequired, {
              sessionID: launch.sessionID,
              launchID: launch.launchID,
              reason: SERVER_RESTART_REASON,
            })
            .pipe(Effect.asVoid),
        { concurrency: 1, discard: true },
      )
    })
    return Service.of({ sweep })
  }),
)

export const node = makeGlobalNode({
  service: Service,
  layer,
  deps: [Bus.node, Database.node, HarnessProjector.node],
})
