import { Csp } from "@supercode/core/csp/index"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { response } from "../location"

export const CspHandler = HttpApiBuilder.group(Api, "server.csp", (handlers) =>
  Effect.gen(function* () {
    return handlers.handle(
      "csp.list",
      Effect.fn(function* () {
        const service = yield* Csp.Service
        return yield* response(service.status())
      }),
    )
  }),
)
