import { Server } from "@modelcontextprotocol/server"
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio"

// Reports which process answers, where it runs, and the roots its client advertises right now.
const server = new Server({ name: "roots", version: "1.0.0" }, { capabilities: { tools: {} } })

server.setRequestHandler("tools/list", () =>
  Promise.resolve({ tools: [{ name: "where", inputSchema: { type: "object" as const } }] }),
)
server.setRequestHandler("tools/call", async () => {
  const roots = await server.listRoots()
  const where = { pid: process.pid, cwd: process.cwd(), roots: roots.roots.map((root) => root.uri) }
  return { content: [{ type: "text" as const, text: JSON.stringify(where) }] }
})

await server.connect(new StdioServerTransport())
