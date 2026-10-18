import { RemoteFrame } from "@supercode/schema/remote-frame"
import { Schema } from "effect"
import { RemoteMachine } from "@supercode/schema/remote-machine"
import { HttpApiEndpoint, HttpApiGroup, HttpApiSchema, OpenApi } from "effect/unstable/httpapi"
import { UnauthorizedError } from "../../errors.js"
import { MachineNotFoundError, RateLimitedError } from "../errors.js"

/**
 * Issues a single-use nonce the machine signs before upgrading to a socket.
 * Unauthenticated because the nonce *is* the pre-auth step; the public key in
 * the request identifies the machine and a wrong key simply cannot produce a
 * valid signature.
 */
export const MachinePublicGroup = HttpApiGroup.make("remote.machine.public")
  .add(
    HttpApiEndpoint.post("machine.challenge", "/api/remote/machine/challenge", {
      payload: RemoteMachine.ChallengeInput,
      success: RemoteMachine.Challenge,
      error: [MachineNotFoundError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.challenge",
        summary: "Request a socket challenge",
        description:
          "Returns a single-use, short-lived nonce for the machine to sign. The nonce is consumed when presented, so a captured frame cannot be replayed.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "machine challenge", description: "Pre-socket machine authentication." }))

/** Account-scoped machine management. */
const WorkspaceList = Schema.Struct({
  revision: Schema.Number,
  data: Schema.Array(RemoteFrame.Workspace),
}).annotate({ identifier: "RemoteMachine.WorkspaceList" })

const SessionList = Schema.Struct({
  revision: Schema.Number,
  data: Schema.Array(RemoteFrame.Session),
}).annotate({ identifier: "RemoteMachine.SessionList" })

export const MachineGroup = HttpApiGroup.make("remote.machine")
  .add(
    HttpApiEndpoint.get("machine.list", "/api/remote/machine", {
      success: RemoteMachine.MachineList,
      error: [UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.list",
        summary: "List paired machines",
        description: "Every machine paired to the calling account, with its connection status and last-seen time.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("machine.get", "/api/remote/machine/:id", {
      params: { id: RemoteMachine.ID },
      success: RemoteMachine.Info,
      error: [MachineNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.get",
        summary: "Read one machine",
        description:
          "A machine owned by another account reports not-found rather than forbidden, so existence is not leaked.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.patch("machine.rename", "/api/remote/machine/:id", {
      params: { id: RemoteMachine.ID },
      payload: RemoteMachine.RenameInput,
      success: RemoteMachine.Info,
      error: [MachineNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.rename",
        summary: "Rename a machine",
        description: "Changes the display name only.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("machine.workspace.list", "/api/remote/machine/:id/workspace", {
      params: { id: RemoteMachine.ID },
      success: WorkspaceList,
      error: [MachineNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.workspace.list",
        summary: "Workspaces on a machine",
        description:
          "The directories this machine can run a session in, grouped by project. Served from the control plane's index of the last snapshot the machine published, so it is available while the machine is offline and is a cache rather than the authority.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.get("machine.session.list", "/api/remote/machine/:id/session", {
      params: { id: RemoteMachine.ID },
      query: {
        limit: Schema.optional(
          Schema.NumberFromString.check(Schema.isInt(), Schema.isGreaterThan(0), Schema.isLessThanOrEqualTo(200)),
        ),
      },
      success: SessionList,
      error: [MachineNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.session.list",
        summary: "Sessions on a machine",
        description:
          "Recent sessions, newest activity first, from the same index. `revision` lets a client notice a stale view instead of merging one.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.delete("machine.revoke", "/api/remote/machine/:id", {
      params: { id: RemoteMachine.ID },
      success: HttpApiSchema.NoContent,
      error: [MachineNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "machine.revoke",
        summary: "Unpair a machine",
        description:
          "Revokes every key for the machine, closes its socket and every client stream for it, and clears its index rows. Local sessions on the machine keep running.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "machine", description: "Paired machines and their keys." }))
