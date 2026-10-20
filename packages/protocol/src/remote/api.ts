/**
 * Kept separate from the local server's `"server"` API: exposing that surface to the internet would publish `fs.*`, `pty.*`, `credential.*` and `debug.*` to any account.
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
