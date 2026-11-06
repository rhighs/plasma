import { Aclp } from "@plasma/core/aclp/index"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { response } from "../location"

export const AclpHandler = HttpApiBuilder.group(Api, "server.aclp", (handlers) =>
  Effect.gen(function* () {
    return handlers.handle(
      "aclp.list",
      Effect.fn(function* () {
        const service = yield* Aclp.Service
        return yield* response(service.status())
      }),
    )
  }),
)
