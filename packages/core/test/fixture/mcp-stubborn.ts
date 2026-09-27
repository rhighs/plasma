import { Server } from "@modelcontextprotocol/server"
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio"

// Ignores stdin EOF and SIGTERM, like wrapped or containerized servers that only SIGKILL stops.
process.on("SIGTERM", () => {})
// Bounded so a crashed test run cannot leave it behind for long.
setTimeout(() => process.exit(0), 30_000)
await Bun.write(process.env.MCP_PID_FILE!, String(process.pid))

const server = new Server({ name: "stubborn", version: "1.0.0" }, { capabilities: { tools: {} } })
server.setRequestHandler("tools/list", () => Promise.resolve({ tools: [] }))

await server.connect(new StdioServerTransport())
