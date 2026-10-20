export * as AgentIdentity from "./agent-identity.js"

import path from "path"
import { makeLocationNode } from "@supercode/util/effect/app-node"
import { FSUtil } from "@supercode/util/fs-util"
import { Global } from "@supercode/util/global"
import { Context, Effect, Layer, Option, Schedule, Schema } from "effect"
import { ConfigAgent } from "@supercode/schema/config/agent"
import { Event } from "@supercode/schema/config"
import { Bus } from "./bus.js"
import { Config } from "./config.js"
import { ConfigMarkdown } from "./config/markdown.js"
import { Agent } from "./agent.js"
import { Location } from "./location.js"

export const Scope = Schema.Literals(["project", "global"])
export type Scope = typeof Scope.Type

export const Patch = Schema.Struct({
  description: Schema.String.pipe(Schema.optionalKey),
  system: Schema.String.pipe(Schema.optionalKey),
  color: ConfigAgent.Color.pipe(Schema.optionalKey),
  steps: ConfigAgent.Info.fields.steps.pipe(Schema.optionalKey),
  timeout: ConfigAgent.Info.fields.timeout.pipe(Schema.optionalKey),
})
export type Patch = typeof Patch.Type

export class InvalidIdError extends Schema.TaggedError<InvalidIdError>()("AgentIdentity.InvalidId", {
  id: Schema.String,
  message: Schema.String,
}) {}

export class ConflictError extends Schema.TaggedError<ConflictError>()("AgentIdentity.Conflict", {
  id: Schema.String,
  message: Schema.String,
}) {}

export class NotFoundError extends Schema.TaggedError<NotFoundError>()("AgentIdentity.NotFound", {
  id: Schema.String,
  message: Schema.String,
}) {}

export class PendingError extends Schema.TaggedError<PendingError>()("AgentIdentity.Pending", {
  id: Schema.String,
  message: Schema.String,
}) {}

export type Error = InvalidIdError | ConflictError | NotFoundError | PendingError | FSUtil.Error

export interface SaveInput {
  readonly id: string
  readonly scope: Scope
  readonly description?: string
  readonly agent: Agent.Info
  readonly provenance: Agent.Provenance
}

export interface Interface {
  readonly save: (input: SaveInput) => Effect.Effect<Agent.Info, Error>
  readonly update: (id: string, patch: Patch) => Effect.Effect<Agent.Info, Error>
}

export class Service extends Context.Service<Service, Interface>()("@supercode/AgentIdentity") {}

const idPattern = /^[A-Za-z0-9][A-Za-z0-9._-]*$/
const hex = /^#[0-9a-fA-F]{6}$/
const decodeInfo = Schema.decodeUnknownOption(ConfigAgent.Info)

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const global = yield* Global.Service
    const location = yield* Location.Service
    const agents = yield* Agent.Service
    const config = yield* Config.Service
    const bus = yield* Bus.Service

    const file = (scope: Scope, id: string) =>
      path.join(
        scope === "project" ? path.join(location.project.directory, ".supercode") : global.config,
        "agents",
        `${id}.md`,
      )

    const settle = Effect.fnUntraced(function* (id: string, done: (info: Agent.Info) => boolean) {
      yield* config.reload?.() ?? Effect.void
      yield* bus.publish(Event.Updated, {})
      const loaded = yield* agents.get(Agent.ID.make(id)).pipe(
        Effect.flatMap((info) => (info && done(info) ? Effect.succeed(info) : Effect.fail("pending" as const))),
        Effect.retry({ schedule: Schedule.spaced("50 millis"), times: 100 }),
        Effect.option,
      )
      if (Option.isNone(loaded))
        return yield* new PendingError({ id, message: "The agent definition was written but is not loaded yet" })
      return loaded.value
    })

    const write = (target: string, data: Record<string, unknown>, system: string | undefined) =>
      fs.writeWithDirs(target, ConfigMarkdown.stringify(system ?? "", data))

    return Service.of({
      save: Effect.fn("AgentIdentity.save")(function* (input) {
        if (!idPattern.test(input.id))
          return yield* new InvalidIdError({ id: input.id, message: `Invalid agent identity name: ${input.id}` })
        const target = file(input.scope, input.id)
        if ((yield* agents.get(Agent.ID.make(input.id))) || (yield* fs.existsSafe(target)))
          return yield* new ConflictError({ id: input.id, message: `Agent already exists: ${input.id}` })
        const src = input.agent
        const cfg = new ConfigAgent.Info({
          ...(src.model
            ? {
                model: {
                  providerID: src.model.providerID,
                  model: src.model.id,
                  ...(src.model.variant ? { variant: src.model.variant } : {}),
                },
              }
            : {}),
          description: input.description ?? src.description,
          mode: src.mode,
          hidden: src.hidden,
          ...(src.color && hex.test(src.color) ? { color: src.color } : {}),
          ...(src.steps === undefined ? {} : { steps: src.steps }),
          ...(src.timeout === undefined ? {} : { timeout: src.timeout }),
          permissions: src.permissions,
          provenance: input.provenance,
        })
        const data = JSON.parse(JSON.stringify(Schema.encodeSync(ConfigAgent.Info)(cfg)))
        yield* write(target, data, src.system)
        return yield* settle(input.id, () => true)
      }),
      update: Effect.fn("AgentIdentity.update")(function* (id, patch) {
        if (!idPattern.test(id)) return yield* new InvalidIdError({ id, message: `Invalid agent identity name: ${id}` })
        const found = (yield* Effect.filter([file("project", id), file("global", id)], fs.existsSafe))[0]
        const text = found ? yield* fs.readFileStringSafe(found) : undefined
        const markdown = text === undefined ? undefined : ConfigMarkdown.parseOption(text)
        if (!found || !markdown?.data.provenance)
          return yield* new NotFoundError({ id, message: `Saved agent identity not found: ${id}` })
        const { system, ...rest } = patch
        const data = { ...markdown.data, ...rest }
        const body = system ?? markdown.content.trim()
        if (Option.isNone(decodeInfo({ ...data, system: body })))
          return yield* new InvalidIdError({ id, message: `Invalid agent identity update: ${id}` })
        yield* write(found, data, body)
        return yield* settle(id, (info) =>
          Object.entries(patch).every(([key, val]) => info[key as keyof Agent.Info] === val),
        )
      }),
    })
  }),
)

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [FSUtil.node, Global.node, Location.node, Agent.node, Config.node, Bus.node],
})
