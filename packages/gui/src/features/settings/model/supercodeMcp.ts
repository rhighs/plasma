import type { McpAddInput, McpServer } from "@supercode/client"
import {
  createSupercodeTransport,
  type SupercodeMcpAction,
} from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type SupercodeMcpServer = McpServer

/** The server supplies status and scope, not a machine ID or a safe MCP config document. */
export async function listSupercodeMcp(directory: string): Promise<SupercodeMcpServer[]> {
  return createSupercodeTransport().mcp(directory)
}

export async function actSupercodeMcp(directory: string, server: string, action: SupercodeMcpAction) {
  return createSupercodeTransport().mcpAct(directory, server, action)
}

export async function authSupercodeMcp(directory: string, integrationID: string) {
  const { openUrl } = await import("@tauri-apps/plugin-opener")
  return createSupercodeTransport().mcpAuth(directory, integrationID, openUrl)
}

export async function addSupercodeMcp(directory: string, server: string, text: string) {
  return createSupercodeTransport().mcpAdd(directory, server, parseSupercodeMcpConfig(text))
}

export function supercodeMcpActions(server: SupercodeMcpServer): SupercodeMcpAction[] {
  switch (server.status.status) {
    case "connected":
      return ["disconnect", "remove"]
    case "pending":
    case "needs_auth":
      return ["remove"]
    case "disabled":
    case "failed":
      return ["connect", "remove"]
  }
}

export function supercodeMcpRemoveWarning(server: SupercodeMcpServer) {
  return server.scope === "global"
    ? `Remove ${server.name} from the running server? It is a global server shared across locations. This lasts until the server restarts.`
    : `Remove ${server.name} from the running server? This lasts until the server restarts.`
}

export function parseSupercodeMcpConfig(text: string): McpAddInput["config"] {
  const src = text.trim()
  if (/^https?:\/\//.test(src)) return { type: "remote", url: src }
  if (!src.startsWith("{")) return { type: "local", command: src.split(/\s+/) }
  const val: unknown = JSON.parse(src)
  if (!val || typeof val !== "object" || Array.isArray(val)) throw new Error("Configuration must be a JSON object")
  const type = (val as { type?: unknown }).type
  if (type !== "local" && type !== "remote") throw new Error('Configuration needs "type": "local" or "remote"')
  return val as McpAddInput["config"]
}

export function supercodeMcpStatus(server: SupercodeMcpServer) {
  switch (server.status.status) {
    case "connected":
      return "Connected"
    case "pending":
      return "Connecting"
    case "disabled":
      return "Disabled"
    case "failed":
      return "Failed"
    case "needs_auth":
      return "Needs authentication"
  }
}

export function supercodeMcpDetail(server: SupercodeMcpServer) {
  switch (server.status.status) {
    case "connected":
      return "Tools are available under the session's existing permissions."
    case "pending":
      return server.status.attempt ? `Connection pending (attempt ${server.status.attempt}).` : "Connection pending."
    case "disabled":
      return "Disabled in the server configuration. No tools are available."
    case "failed":
      return "The connection failed. Check the command or URL, then connect again. No tools are available."
    case "needs_auth":
      return "Sign in to use this server. No tools are available until you do."
  }
}

export function supercodeMcpCanAuth(server: SupercodeMcpServer) {
  return server.status.status === "needs_auth" && server.integrationID !== undefined
}
