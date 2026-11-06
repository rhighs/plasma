export * as Config from "./config.js"

import { Schema } from "effect"
import { ephemeral, inventory } from "./event.js"
import { Permission } from "./permission.js"
import { AbsolutePath, optional } from "./schema.js"
import { ConfigAgent } from "./config/agent.js"
import { ConfigMedia } from "./config/media.js"
import { ConfigCompaction } from "./config/compaction.js"
import { ConfigDatabase } from "./config/database.js"
import { ConfigACLP } from "./config/aclp.js"
import { ConfigCompat } from "./config/compat.js"
import { ConfigCommand } from "./config/command.js"
import { ConfigExperimental } from "./config/experimental.js"
import { ConfigFormatter } from "./config/formatter.js"
import { ConfigGoal } from "./config/goal.js"
import { ConfigHarness } from "./config/harness.js"
import { ConfigHooks } from "./config/hooks.js"
import { ConfigLSP } from "./config/lsp.js"
import { ConfigMCP } from "./config/mcp.js"
import { ConfigModel } from "./config/model.js"
import { ConfigPlugin } from "./config/plugin.js"
import { ConfigProvider } from "./config/provider.js"
import { ConfigReference } from "./config/reference.js"
import { ConfigWebSearch } from "./config/websearch.js"
import { ConfigToolOutput } from "./config/tool-output.js"
import { ConfigWatcher } from "./config/watcher.js"
import { ConfigWarming } from "./config/warming.js"
import { ConfigWorkflow } from "./config/workflow.js"
import { ConfigWorktree } from "./config/worktree.js"

export class Info extends Schema.Class<Info>("Config.Info")({
  $schema: optional(Schema.String).annotate({
    description: "JSON schema reference for configuration validation",
  }),
  shell: Schema.String.pipe(optional).annotate({
    description: "Default shell to use for terminal and shell tool execution",
  }),
  model: ConfigModel.Selection.pipe(optional).annotate({
    description: "Default model to use when no session or agent model is selected",
  }),
  model_tiers: ConfigModel.Tiers.pipe(optional).annotate({
    description:
      "Models the subagent tool can select by tier name (fast, standard, strong). Each tier resolves from the highest-priority config that sets it.",
  }),
  default_agent: Schema.String.pipe(optional).annotate({
    description: "Default primary agent to use when no session agent is selected",
  }),
  update: Schema.Literals(["disable", "notify", "auto"]).pipe(optional).annotate({
    description: "Disable updates, notify when one is available, or install updates automatically",
  }),
  share: Schema.Literals(["manual", "auto", "disabled"]).pipe(optional).annotate({
    description: "Control whether sessions may be shared manually, automatically, or not at all",
  }),
  enterprise: Schema.Struct({
    url: Schema.String.pipe(optional),
  })
    .pipe(optional)
    .annotate({
      description: "Enterprise sharing service configuration",
    }),
  username: Schema.String.pipe(optional).annotate({
    description: "Username displayed in conversations and used for telemetry identity",
  }),
  permissions: Permission.Ruleset.pipe(optional).annotate({
    description: "Ordered tool permission rules applied to agent tool use",
  }),
  agents: Schema.Record(Schema.String, ConfigAgent.Info).pipe(optional).annotate({
    description: "Named built-in agent overrides and custom agent definitions",
  }),
  snapshots: Schema.Boolean.pipe(optional).annotate({
    description: "Enable snapshots used for undo and revert behavior",
  }),
  prompt_suggestion: Schema.Boolean.pipe(optional).annotate({
    description: "Suggest the user's next prompt after each turn (default: true)",
  }),
  watcher: ConfigWatcher.Info.pipe(optional).annotate({
    description: "Filesystem watcher configuration",
  }),
  formatter: ConfigFormatter.Info.pipe(optional).annotate({
    description: "Enable built-in formatters or configure formatter overrides",
  }),
  lsp: ConfigLSP.Info.pipe(optional).annotate({
    description: "Enable built-in language servers or configure server overrides",
  }),
  media: ConfigMedia.Info.pipe(optional).annotate({
    description: "Media processing configuration",
  }),
  tool_output: ConfigToolOutput.Info.pipe(optional).annotate({
    description: "Tool output truncation thresholds",
  }),
  database: ConfigDatabase.Info.pipe(optional).annotate({
    description: "Local database retention and size reporting",
  }),
  mcp: ConfigMCP.Info.pipe(optional).annotate({
    description: "MCP server configuration",
  }),
  aclp: ConfigACLP.Info.pipe(optional).annotate({
    description: "Agent Context Lifecycle Protocol provider configuration",
  }),
  compaction: ConfigCompaction.Info.pipe(optional).annotate({
    description: "Conversation compaction behavior",
  }),
  skills: Schema.String.pipe(Schema.Array, optional).annotate({
    description: "Additional paths or URLs to discover skills from",
  }),
  commands: Schema.Record(Schema.String, ConfigCommand.Info).pipe(optional).annotate({
    description: "Named slash command definitions",
  }),
  instructions: Schema.String.pipe(Schema.Array, optional).annotate({
    description: "Additional paths or URLs supplying ambient instructions",
  }),
  references: ConfigReference.Info.pipe(optional).annotate({
    description: "Named local directories or Git repositories available as external context",
  }),
  websearch: ConfigWebSearch.Selection.pipe(optional).annotate({
    description: "Web search provider selection",
  }),
  plugins: ConfigPlugin.Plugins.pipe(optional).annotate({
    description: "Ordered plugin enablement directives and external package declarations",
  }),
  worktree: ConfigWorktree.Info.pipe(optional).annotate({
    description: "Directory defaults for local worktree creation",
  }),
  warming: ConfigWarming.Warming.pipe(optional).annotate({
    description: "Keep recently active sessions warm with transient model requests (default: false)",
  }),
  hooks: ConfigHooks.Info.pipe(optional).annotate({
    description:
      "Shell commands run on workflow, task, tool, model, compaction and idle events; they can block or add feedback",
  }),
  compat: ConfigCompat.Info.pipe(optional).annotate({
    description: "Opt-in compatibility with other agents' installed skills, commands and MCP servers",
  }),
  goal: ConfigGoal.Info.pipe(optional).annotate({
    description: "Session goal behavior",
  }),
  harness: ConfigHarness.Info.pipe(optional).annotate({
    description: "Server-owned Codex and Claude harness launch configuration without credentials or environment values",
  }),
  workflow: ConfigWorkflow.Info.pipe(optional).annotate({
    description: "Workflow verification gates and limits",
  }),
  providers: Schema.Record(Schema.String, ConfigProvider.Info).pipe(optional),
  experimental: ConfigExperimental.Info.pipe(optional),
}) {}

const field = <S extends Schema.Top>(schema: S) => Schema.optionalKey(Schema.NullOr(Schema.toEncoded(schema)))
const entries = <S extends Schema.Top>(schema: S) =>
  Schema.optionalKey(Schema.Record(Schema.String, Schema.NullOr(Schema.toEncoded(schema))))
const handlers = field(Schema.Array(ConfigHooks.Handler))

export const Patch = Schema.Struct({
  shell: field(Schema.String),
  model: field(Schema.String),
  model_tiers: Schema.optionalKey(
    Schema.Struct({ fast: field(Schema.String), standard: field(Schema.String), strong: field(Schema.String) }),
  ),
  compat: Schema.optionalKey(
    Schema.Struct({
      claude: Schema.optionalKey(Schema.Struct({ skills: field(Schema.Boolean), mcp: field(Schema.Boolean) })),
    }),
  ),
  goal: Schema.optionalKey(
    Schema.Struct({ auto_continue: field(Schema.Boolean), auto_complete: field(Schema.Boolean) }),
  ),
  compaction: Schema.optionalKey(
    Schema.Struct({
      auto: field(Schema.Boolean),
      keep: Schema.optionalKey(Schema.Struct({ tokens: field(Schema.Number) })),
      buffer: field(Schema.Number),
    }),
  ),
  experimental: Schema.optionalKey(
    Schema.Struct({ subagent_depth: field(Schema.Number), subagent_timeout: field(Schema.Number) }),
  ),
  workflow: Schema.optionalKey(
    Schema.Struct({
      verify: field(Schema.Array(Schema.String)),
      max_parallel: field(Schema.Number),
      max_tasks: field(Schema.Number),
    }),
  ),
  hooks: Schema.optionalKey(
    Schema.Struct(
      Object.fromEntries(ConfigHooks.Event.literals.map((event) => [event, handlers])) as Record<
        ConfigHooks.Event,
        typeof handlers
      >,
    ),
  ),
  mcp: Schema.optionalKey(Schema.Struct({ servers: entries(ConfigMCP.Server) })),
  aclp: Schema.optionalKey(Schema.Struct({ providers: entries(ConfigACLP.Provider) })),
  providers: entries(ConfigProvider.Info),
  agents: entries(Schema.Struct({ model: field(ConfigModel.Selection) })),
}).annotate({
  identifier: "Config.Patch",
  description:
    "Global config fields to change. `null` removes a key; each provided record entry replaces that entry, while `agents` entries patch only the fields they name. Values are validated with the same pipeline reload uses.",
})
export interface Patch extends Schema.Schema.Type<typeof Patch> {}

export class Document extends Schema.Class<Document>("Config.Document")({
  type: Schema.Literal("document"),
  path: AbsolutePath.pipe(optional),
  info: Info,
}) {}

export class Directory extends Schema.Class<Directory>("Config.Directory")({
  type: Schema.Literal("directory"),
  path: AbsolutePath,
}) {}

export const Entry = Schema.Union([Document, Directory]).annotate({
  identifier: "Config.Entry",
})
export type Entry = typeof Entry.Type

const Updated = ephemeral({
  type: "config.updated",
  schema: {},
})

export const Event = { Updated, Definitions: inventory(Updated) }
