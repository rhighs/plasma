import type { McpServer } from "@supercode/client"
import { createSupercodeTransport } from "../../../integrations/harness/providers/supercode/supercodeTransport"

export type SupercodeMcpServer = McpServer

/** The server supplies status and scope, not a machine ID or a safe MCP config document. */
export async function listSupercodeMcp(directory: string): Promise<SupercodeMcpServer[]> {
  return createSupercodeTransport().mcp(directory)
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
      return "The server reported a connection error. Inspect it with the CLI; no tools are available."
    case "needs_auth":
      return "Authentication is required through the CLI; no tools are available."
  }
}
