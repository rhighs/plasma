import { expect } from "bun:test"
import { Session } from "@supercode/core/session"
import { Snapshot } from "@supercode/core/snapshot"
import { UnknownError } from "@supercode/protocol/errors"
import { Effect } from "effect"
import { it } from "../../core/test/lib/effect"
import { failedSnapshot } from "../src/handlers/session-error"

const sessionID = Session.ID.make("ses_snapshot_error")

it.live("surfaces a snapshot pruned by retention with its own message", () =>
  Effect.gen(function* () {
    const message = "Cannot undo: the snapshot is no longer available (snapshots are kept for 14 days)."
    const error = yield* failedSnapshot(
      "stage session revert",
      sessionID,
    )(new Snapshot.Error({ operation: "restore", message, unavailable: true })).pipe(Effect.flip)

    expect(error).toBeInstanceOf(UnknownError)
    expect(error.message).toBe(message)
    expect(error.ref).toBeUndefined()
  }),
)

it.live("keeps other snapshot failures behind a log reference", () =>
  Effect.gen(function* () {
    const error = yield* failedSnapshot(
      "stage session revert",
      sessionID,
    )(new Snapshot.Error({ operation: "restore", message: "fatal: index.lock exists" })).pipe(Effect.flip)

    expect(error.message).toBe("Unexpected server error. Check server logs for details.")
    expect(error.ref).toStartWith("err_")
  }),
)
