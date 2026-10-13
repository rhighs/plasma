import { RemotePairing } from "@supercode/schema/remote-pairing"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { UnauthorizedError } from "../../errors.js"
import { PairingOwnershipError, PairingRequestNotFoundError, RateLimitedError } from "../errors.js"

/**
 * The machine half of the pairing ceremony. Both endpoints are unauthenticated
 * by necessity — the machine has no credential yet — so both are rate limited
 * and the device code is the only secret that identifies a request.
 */
export const PairingPublicGroup = HttpApiGroup.make("remote.pairing")
  .add(
    HttpApiEndpoint.post("pairing.start", "/api/remote/pairing", {
      payload: RemotePairing.StartInput,
      success: RemotePairing.StartResult,
      error: [RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "pairing.start",
        summary: "Start a pairing request",
        description:
          "Registers a machine public key against a pending request and returns a device code (the machine's secret) plus a short user code for a human to approve. Only hashes of the device code and the user code are stored.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("pairing.poll", "/api/remote/pairing/poll", {
      payload: RemotePairing.PollInput,
      success: RemotePairing.PollResult,
      error: [RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "pairing.poll",
        summary: "Poll a pairing request",
        description:
          "Reports whether the request is still pending, approved, denied or expired. The enrollment material is returned exactly once, on the first poll after approval.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "pairing", description: "Machine pairing ceremony." }))

/** The human half of the ceremony: require a signed-in account. */
export const PairingApprovalGroup = HttpApiGroup.make("remote.pairing.approval")
  .add(
    HttpApiEndpoint.get("pairing.preview", "/api/remote/pairing/:userCode", {
      params: { userCode: RemotePairing.UserCode },
      success: RemotePairing.Preview,
      error: [PairingRequestNotFoundError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "pairing.preview",
        summary: "Preview a pairing request",
        description:
          "What the approving account sees before committing: machine name, host, key fingerprint and expiry. Returns nothing else about the machine.",
      }),
    ),
  )
  .add(
    HttpApiEndpoint.post("pairing.approve", "/api/remote/pairing/approve", {
      payload: RemotePairing.ApproveInput,
      success: RemotePairing.Preview,
      error: [PairingRequestNotFoundError, PairingOwnershipError, UnauthorizedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "pairing.approve",
        summary: "Approve or deny a pairing request",
        description:
          "Binds the pending request to the calling account and mints the machine. Denying marks the request denied, which the polling machine observes as a terminal state.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "pairing approval", description: "Approve a machine from an account." }))
