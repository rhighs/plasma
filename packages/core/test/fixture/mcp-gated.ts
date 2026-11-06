import fs from "node:fs"
import { Server } from "@modelcontextprotocol/server"
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio"

// Holds initialize until the test opens the gate, so a test can count how many starts run at once.
const gate = process.env.MCP_GATE_FILE!
const deadline = Date.now() + 20_000
while (!fs.existsSync(gate)) {
  if (Date.now() > deadline) process.exit(1)
  await Bun.sleep(20)
}

const server = new Server({ name: "gated", version: "1.0.0" }, { capabilities: { tools: {} } })
server.setRequestHandler("tools/list", () => Promise.resolve({ tools: [] }))

await server.connect(new StdioServerTransport())
