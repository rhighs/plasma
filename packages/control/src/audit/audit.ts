export * as Audit from "./audit.js"

import { Context, Effect, Layer } from "effect"
import { Database } from "../db.js"

/**
 * The audit trail.
 *
 * One row per security-relevant event: who acted, what they did, to which
 * target, and how it ended. The interface deliberately has no payload
 * parameter — an action is recorded by name, never by what it carried — so
 * "the audit table contains no content" is a property of the type, not of
 * every call site remembering to trim its arguments.
 */
export interface Event {
  readonly accountID?: string
  readonly machineID?: string
  /** Who acted: a signed-in account through HTTP, or a client through the socket. */
  readonly actor: "account" | "client" | "machine"
  /** A stable action name, e.g. `machine.pair`, `machine.revoke`, or a relayed method. */
  readonly action: string
  /** What was acted on, when that is narrower than the account or machine. */
  readonly target?: string
  /** `ok`, or the error code the caller received. */
  readonly result: string
}

export interface Interface {
  readonly record: (event: Event) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/control/Audit") {}

export function make(): Effect.Effect<Interface, never, Database.Service> {
  return Effect.gen(function* () {
    const db = yield* Database.Service

    const record: Interface["record"] = (event) =>
      Effect.promise(
        () =>
          db.sql`
            INSERT INTO audit_event (id, account_id, machine_id, actor, action, target, result, created_at)
            VALUES (
              ${"aud_" + crypto.randomUUID()}, ${event.accountID ?? null}, ${event.machineID ?? null},
              ${event.actor}, ${event.action}, ${event.target ?? null}, ${event.result}, ${Date.now()}
            )
          `,
      ).pipe(Effect.orDie)

    return { record } satisfies Interface
  })
}

export const layer = Layer.effect(Service, make())
