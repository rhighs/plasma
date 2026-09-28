export * as ConfigCompat from "./compat.js"

import { Schema } from "effect"
import { optional } from "../schema.js"

export const Claude = Schema.Struct({
  skills: Schema.Boolean.pipe(optional).annotate({
    description:
      "Load Claude Code skills and commands (~/.claude/skills, ~/.claude/commands, <project>/.claude/skills, <project>/.claude/commands and enabled Claude Code plugins). Defaults to false.",
  }),
  mcp: Schema.Boolean.pipe(optional).annotate({
    description:
      "Load Claude Code MCP servers (~/.claude.json and approved <project>/.mcp.json servers). Supercode servers win on name clashes. Defaults to false.",
  }),
}).annotate({ identifier: "Config.Compat.Claude" })

export const Info = Schema.Struct({
  claude: Claude.pipe(optional),
}).annotate({ identifier: "Config.Compat" })
export interface Info extends Schema.Schema.Type<typeof Info> {}
