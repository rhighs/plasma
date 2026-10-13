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
        description: "A machine owned by another account reports not-found rather than forbidden, so existence is not leaked.",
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
      OpenApi.annotations({ identifier: "machine.rename", summary: "Rename a machine", description: "Changes the display name only." }),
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
