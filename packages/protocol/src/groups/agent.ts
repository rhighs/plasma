import { Agent } from "@supercode/schema/agent"
import { Location } from "@supercode/schema/location"
import { Schema } from "effect"
import { HttpApiEndpoint, HttpApiGroup, OpenApi } from "effect/unstable/httpapi"
import { LocationQuery, locationQueryOpenApi } from "./location.js"
import { SessionID } from "@supercode/schema/session-id"
import { NonNegativeInt, PositiveInt } from "@supercode/schema/schema"
import {
  AgentNotFoundError,
  ConflictError,
  InvalidRequestError,
  ServiceUnavailableError,
  SessionNotFoundError,
} from "../errors.js"

export const AgentGroup = HttpApiGroup.make("server.agent")
  .add(
    HttpApiEndpoint.get("agent.list", "/api/agent", {
      query: LocationQuery,
      success: Location.response(Schema.Array(Agent.Info)),
      error: ServiceUnavailableError,
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "agent.list",
          summary: "List agents",
          description: "Retrieve currently registered agents.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.get("agent.get", "/api/agent/:agentID", {
      params: { agentID: Agent.ID },
      query: LocationQuery,
      success: Location.response(Agent.Info),
      error: [AgentNotFoundError, ServiceUnavailableError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "agent.get",
          summary: "Get agent",
          description: "Retrieve a single currently registered agent.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.post("agent.save", "/api/agent", {
      query: LocationQuery,
      payload: Schema.Struct({
        sessionID: SessionID,
        id: Agent.ID,
        scope: Schema.Literals(["project", "global"]),
        description: Schema.String.pipe(Schema.optionalKey),
      }),
      success: Location.response(Agent.Info),
      error: [InvalidRequestError, SessionNotFoundError, AgentNotFoundError, ConflictError, ServiceUnavailableError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "agent.save",
          summary: "Save agent",
          description:
            "Save the agent a session runs as a durable agent definition file in project or global scope, recording the session as provenance. Credentials are never written.",
        }),
      ),
  )
  .add(
    HttpApiEndpoint.patch("agent.update", "/api/agent/:agentID", {
      params: { agentID: Agent.ID },
      query: LocationQuery,
      payload: Schema.Struct({
        description: Schema.String.pipe(Schema.optionalKey),
        system: Schema.String.pipe(Schema.optionalKey),
        color: Schema.String.check(Schema.isPattern(/^#[0-9a-fA-F]{6}$/)).pipe(Schema.optionalKey),
        steps: PositiveInt.pipe(Schema.optionalKey),
        timeout: NonNegativeInt.pipe(Schema.optionalKey),
      }),
      success: Location.response(Agent.Info),
      error: [InvalidRequestError, AgentNotFoundError, ConflictError, ServiceUnavailableError],
    })
      .annotateMerge(locationQueryOpenApi)
      .annotateMerge(
        OpenApi.annotations({
          identifier: "agent.update",
          summary: "Update saved agent",
          description: "Edit the definition file of a previously saved agent.",
        }),
      ),
  )
  .annotateMerge(OpenApi.annotations({ title: "agent" }))
