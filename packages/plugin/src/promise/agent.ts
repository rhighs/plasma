import type { AgentApi } from "@supercode/client/promise/api"
import type { Agent } from "@supercode/schema/agent"
import type { Transform } from "./registration.js"
import type { DeepMutable } from "./types.js"

export interface AgentEditor {
  list(): readonly DeepMutable<Agent.Info>[]
  get(id: string): DeepMutable<Agent.Info> | undefined
  default(id: string | undefined): void
  update(id: string, update: (agent: DeepMutable<Agent.Info>) => void): void
  remove(id: string): void
}

export interface AgentDomain extends Omit<AgentApi, "save" | "update"> {
  readonly transform: Transform<AgentEditor>
  readonly reload: () => Promise<void>
}
