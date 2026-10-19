import type { AgentApi } from "@supercode/client/effect/api"
import type { Agent } from "@supercode/schema/agent"
import type { Effect, Types } from "effect"
import type { Transform } from "./registration.js"

export interface AgentEditor {
  list(): readonly Types.DeepMutable<Agent.Info>[]
  get(id: string): Types.DeepMutable<Agent.Info> | undefined
  default(id: string | undefined): void
  update(id: string, update: (agent: Types.DeepMutable<Agent.Info>) => void): void
  remove(id: string): void
}

export interface AgentDomain extends Omit<AgentApi<unknown>, "save" | "update"> {
  readonly transform: Transform<AgentEditor>
  readonly reload: () => Effect.Effect<void>
}
