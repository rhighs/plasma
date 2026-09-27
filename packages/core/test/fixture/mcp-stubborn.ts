import { Server } from "@modelcontextprotocol/server"
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio"

// Ignores stdin EOF and SIGTERM, like wrapped or containerized servers that only SIGKILL stops.
process.on("SIGTERM", () => {})
setInterval(() => {}, 60_000)
await Bun.write(process.env.MCP_PID_FILE!, String(process.pid))

const server = new Server({ name: "stubborn", version: "1.0.0" }, { capabilities: { tools: {} } })
server.setRequestHandler("tools/list", () => Promise.resolve({ tools: [] }))

await server.connect(new StdioServerTransport())
