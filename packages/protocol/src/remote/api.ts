/**
 * The remote control-plane API.
 *
 * Deliberately narrow and separate from the local server's `"server"` API:
 * exposing the local surface to the internet would publish `fs.*`, `pty.*`,
 * `credential.*` and `debug.*` to any authenticated account. This contract
 * carries only account, pairing, machine and (in later units) relayed session
 * operations.
 *
 * Authenticated endpoints declare `UnauthorizedError` rather than depending on
 * an HTTP middleware identity: the control plane resolves the caller from the
 * request in the handler, and the declared error is what makes the requirement
 * visible in the contract and in the OpenAPI document.
 */
import { HttpApi, OpenApi } from "effect/unstable/httpapi"
import { AccountPublicGroup, AccountSessionGroup } from "./groups/account.js"
import { ClientGroup } from "./groups/client.js"
import { HealthGroup } from "./groups/health.js"
import { MachineGroup, MachinePublicGroup } from "./groups/machine.js"
import { PairingApprovalGroup, PairingPublicGroup } from "./groups/pairing.js"

export const RemoteApi = HttpApi.make("remote")
  .add(HealthGroup)
  .add(AccountPublicGroup)
  .add(AccountSessionGroup)
  .add(PairingPublicGroup)
  .add(PairingApprovalGroup)
  .add(MachinePublicGroup)
  .add(MachineGroup)
  .add(ClientGroup)
  .annotateMerge(
    OpenApi.annotations({
      title: "supercode remote",
      description:
        "Control-plane API for the remote control product. Requires an account access token unless stated otherwise.",
    }),
  )
