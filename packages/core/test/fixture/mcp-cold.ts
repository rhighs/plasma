import fs from "node:fs"
import { Server } from "@modelcontextprotocol/server"
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio"

// The first launch never answers initialize, like a cold `npx` install under load; later launches do.
const launches = process.env.MCP_LAUNCH_FILE!
fs.appendFileSync(launches, "launch\n")
const cold = fs.readFileSync(launches, "utf8").trim().split("\n").length === 1

const server = new Server({ name: "cold", version: "1.0.0" }, { capabilities: { tools: {} } })
server.setRequestHandler("tools/list", () =>
  Promise.resolve({ tools: [{ name: "warm", inputSchema: { type: "object" as const } }] }),
)

if (cold) setTimeout(() => process.exit(0), 30_000)
if (!cold) await server.connect(new StdioServerTransport())
