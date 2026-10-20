import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { UnauthorizedError } from "../../errors.js"
import { RateLimitedError } from "../errors.js"

const Ticket = Schema.Struct({
  ticket: Schema.String,
  expires_in: Schema.Number,
}).annotate({ identifier: "RemoteClient.Ticket" })

/** Browsers cannot set WebSocket upgrade headers, so the socket authenticates with a short-lived single-use ticket instead of the access token. */
export const ClientGroup = HttpApiGroup.make("remote.client")
  .add(
    HttpApiEndpoint.post("client.ticket", "/api/remote/client/ticket", {
      payload: Schema.Struct({ label: Schema.optional(Schema.String.check(Schema.isMaxLength(120))) }),
      success: Ticket,
      error: [UnauthorizedError, RateLimitedError],
    }).annotateMerge(
      OpenApi.annotations({
        identifier: "client.ticket",
        summary: "Mint a socket ticket",
        description:
          "Returns a single-use ticket for the client socket. Browsers cannot set headers on a WebSocket upgrade, so the ticket travels in the query string and is consumed on use.",
      }),
    ),
  )
  .annotateMerge(OpenApi.annotations({ title: "client", description: "Client socket entry points." }))
