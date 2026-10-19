import type { AgentInfo } from "@supercode/client"
import type { SupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type SavedAgent = {
  id: string
  name: string
  description: string
  mode: AgentInfo["mode"]
  model?: string
  steps?: number
  timeout?: number
  color?: string
  provenance: NonNullable<AgentInfo["provenance"]>
}

export type AgentScope = "project" | "global"

export type AgentsTransport = Pick<SupercodeTransport, "connect" | "agents" | "saveAgent" | "updateAgent">

const ID = /^[A-Za-z0-9][A-Za-z0-9._-]*$/

export function agentIdError(id: string) {
  if (!id) return "Enter a name."
  if (!ID.test(id)) return "Use letters, digits, dots, dashes and underscores, starting with a letter or digit."
  return ""
}

export function toSavedAgent(info: AgentInfo): SavedAgent | undefined {
  if (!info.provenance) return undefined
  return {
    id: info.id,
    name: info.name,
    description: info.description ?? "",
    mode: info.mode,
    ...(info.model
      ? { model: `${info.model.providerID}/${info.model.id}${info.model.variant ? `#${info.model.variant}` : ""}` }
      : {}),
    ...(info.steps === undefined ? {} : { steps: info.steps }),
    ...(info.timeout === undefined ? {} : { timeout: info.timeout }),
    ...(info.color ? { color: info.color } : {}),
    provenance: info.provenance,
  }
}

export async function listSavedAgents(transport: AgentsTransport, directory: string) {
  if ((await transport.connect()) !== "connected") throw new Error("No Supercode server is connected")
  return (await transport.agents(directory))
    .map(toSavedAgent)
    .filter((agent): agent is SavedAgent => agent !== undefined)
    .sort((a, b) => a.name.localeCompare(b.name))
}

export async function saveAgentFromSession(
  transport: AgentsTransport,
  input: { directory: string; sessionID: string; id: string; scope: AgentScope; description?: string },
) {
  const err = agentIdError(input.id)
  if (err) throw new Error(err)
  if ((await transport.connect()) !== "connected") throw new Error("No Supercode server is connected")
  const saved = toSavedAgent(await transport.saveAgent(input))
  if (!saved || saved.provenance.sessionID !== input.sessionID)
    throw new Error("The server did not record this session as the agent's origin")
  return saved
}

export async function renameAgent(
  transport: AgentsTransport,
  input: { directory: string; id: string; description: string },
) {
  if ((await transport.connect()) !== "connected") throw new Error("No Supercode server is connected")
  const saved = toSavedAgent(await transport.updateAgent(input))
  if (!saved) throw new Error("Only saved agents can be edited")
  return saved
}

export function agentErrorMessage(err: unknown) {
  if (!(err instanceof Error)) return "The server rejected the request."
  if (err.name === "ConflictError") return "An agent with this name already exists."
  if (err.name === "SessionNotFoundError" || err.name === "AgentNotFoundError")
    return "That session or agent no longer exists on the server."
  if (err.name === "InvalidRequestError") return "The server rejected this agent name or scope."
  if (err.name === "ServiceUnavailableError") return "The Supercode server is unavailable. Retry in a moment."
  return err.message || "The server rejected the request."
}
