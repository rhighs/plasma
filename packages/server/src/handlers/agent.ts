import { Agent } from "@supercode/core/agent"
import { AgentIdentity } from "@supercode/core/agent-identity"
import { Session } from "@supercode/core/session"
import { Effect } from "effect"
import { HttpApiBuilder } from "effect/unstable/httpapi"
import { Api } from "../api"
import { catalogReady, response, sessionInfo } from "../location"
import {
  AgentNotFoundError,
  ConflictError,
  InvalidRequestError,
  ServiceUnavailableError,
} from "@supercode/protocol/errors"

const identityError = (err: AgentIdentity.Error) => {
  if (err._tag === "AgentIdentity.InvalidId") return new InvalidRequestError({ message: err.message })
  if (err._tag === "AgentIdentity.Conflict") return new ConflictError({ message: err.message, resource: err.id })
  if (err._tag === "AgentIdentity.NotFound") return new AgentNotFoundError({ agentID: err.id, message: err.message })
  return new ServiceUnavailableError({ service: "agent", message: err.message })
}

export const AgentHandler = HttpApiBuilder.group(Api, "server.agent", (handlers) =>
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    return handlers
      .handle("agent.list", () =>
        Effect.gen(function* () {
          yield* catalogReady
          return yield* response(Agent.Service.use((agent) => agent.list()))
        }),
      )
      .handle(
        "agent.get",
        Effect.fn(function* (ctx) {
          yield* catalogReady
          const agent = yield* Agent.Service.use((service) => service.get(ctx.params.agentID))
          if (!agent)
            return yield* new AgentNotFoundError({
              agentID: ctx.params.agentID,
              message: `Agent not found: ${ctx.params.agentID}`,
            })
          return yield* response(Effect.succeed(agent))
        }),
      )
      .handle(
        "agent.save",
        Effect.fn(function* (ctx) {
          yield* catalogReady
          const session = yield* sessionInfo(sessions, ctx.payload.sessionID)
          const agent = yield* Agent.Service.use((service) => service.select(session.agent))
          if (!agent.info)
            return yield* new AgentNotFoundError({ agentID: agent.id, message: `Agent not found: ${agent.id}` })
          const parent = session.parentID
            ? yield* sessions.get(session.parentID).pipe(Effect.orElseSucceed(() => undefined))
            : undefined
          const saved = yield* AgentIdentity.Service.use((identity) =>
            identity.save({
              id: ctx.payload.id,
              scope: ctx.payload.scope,
              description: ctx.payload.description,
              agent: agent.info!,
              provenance: {
                sessionID: session.id,
                ...(session.title ? { title: session.title } : {}),
                date: new Date().toISOString(),
                agent: agent.id,
                ...(session.parentID
                  ? { parent: { sessionID: session.parentID, ...(parent?.agent ? { agent: parent.agent } : {}) } }
                  : {}),
              },
            }),
          ).pipe(Effect.mapError(identityError))
          return yield* response(Effect.succeed(saved))
        }),
      )
      .handle(
        "agent.update",
        Effect.fn(function* (ctx) {
          yield* catalogReady
          const updated = yield* AgentIdentity.Service.use((identity) =>
            identity.update(ctx.params.agentID, ctx.payload),
          ).pipe(Effect.mapError(identityError))
          return yield* response(Effect.succeed(updated))
        }),
      )
  }),
)
