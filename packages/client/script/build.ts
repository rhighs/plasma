import { NodeFileSystem } from "@effect/platform-node"
import { compile, emitEffectImported, emitEffectShape, emitPromise, write } from "@plasma/httpapi-codegen"
import { ClientApi, effectOmitEndpoints, groupNames, promiseOmitEndpoints } from "@plasma/protocol/client"
import { Agent } from "@plasma/schema/agent"
import { CodeView } from "@plasma/schema/code-view"
import { Command } from "@plasma/schema/command"
import { Config } from "@plasma/schema/config"
import { Credential } from "@plasma/schema/credential"
import { Event } from "@plasma/schema/event"
import { EventLog } from "@plasma/schema/event-log"
import { FileDiff } from "@plasma/schema/file-diff"
import { FileSystem } from "@plasma/schema/filesystem"
import { Form } from "@plasma/schema/form"
import { InstructionEntry } from "@plasma/schema/instruction-entry"
import { Integration } from "@plasma/schema/integration"
import { Location } from "@plasma/schema/location"
import { Lsp } from "@plasma/schema/lsp"
import { Mcp } from "@plasma/schema/mcp"
import { Model } from "@plasma/schema/model"
import { Permission } from "@plasma/schema/permission"
import { PermissionSaved } from "@plasma/schema/permission-saved"
import { Plugin } from "@plasma/schema/plugin"
import { Project } from "@plasma/schema/project"
import { Worktree } from "@plasma/schema/worktree"
import { AgentAttachment, FileAttachment, Prompt, PromptMention } from "@plasma/schema/prompt"
import { PromptInput } from "@plasma/schema/prompt-input"
import { Provider } from "@plasma/schema/provider"
import { Pty } from "@plasma/schema/pty"
import { PtyTicket } from "@plasma/schema/pty-ticket"
import { Question } from "@plasma/schema/question"
import { Reference } from "@plasma/schema/reference"
import { AbsolutePath, PositiveInt, RelativePath } from "@plasma/schema/schema"
import { Session } from "@plasma/schema/session"
import { SessionMessage } from "@plasma/schema/session-message"
import { SessionInbox } from "@plasma/schema/session-inbox"
import { Shell } from "@plasma/schema/shell"
import { Skill } from "@plasma/schema/skill"
import { Theme } from "@plasma/schema/theme"
import { Vcs } from "@plasma/schema/vcs"
import { WebSearch } from "@plasma/schema/websearch"
import { Wiki } from "@plasma/schema/wiki"
import { Effect, Schema } from "effect"
import { fileURLToPath } from "url"

const promiseContract = compile(ClientApi, { groupNames, omitEndpoints: promiseOmitEndpoints })
const effectContract = compile(ClientApi, { groupNames, omitEndpoints: effectOmitEndpoints })
const effectTypeReferences = [
  ...namespaceTypes("Agent", "@plasma/schema/agent", Agent),
  ...namespaceTypes("CodeView", "@plasma/schema/code-view", CodeView),
  ...namespaceTypes("Command", "@plasma/schema/command", Command),
  ...namespaceTypes("Config", "@plasma/schema/config", Config),
  ...namespaceTypes("Credential", "@plasma/schema/credential", Credential),
  ...namespaceTypes("Event", "@plasma/schema/event", Event),
  ...namespaceTypes("EventLog", "@plasma/schema/event-log", EventLog),
  ...namespaceTypes("FileDiff", "@plasma/schema/file-diff", FileDiff),
  ...namespaceTypes("FileSystem", "@plasma/schema/filesystem", FileSystem),
  ...namespaceTypes("Form", "@plasma/schema/form", Form),
  ...namespaceTypes("InstructionEntry", "@plasma/schema/instruction-entry", InstructionEntry),
  ...namespaceTypes("Integration", "@plasma/schema/integration", Integration),
  typeReference("Location.PublicRef", "@plasma/schema/location", Location.PublicRef),
  typeReference("Location.PublicInfo", "@plasma/schema/location", Location.PublicInfo),
  ...namespaceTypes("Lsp", "@plasma/schema/lsp", Lsp),
  ...namespaceTypes("Mcp", "@plasma/schema/mcp", Mcp),
  ...namespaceTypes("Model", "@plasma/schema/model", Model),
  ...namespaceTypes("Permission", "@plasma/schema/permission", Permission),
  ...namespaceTypes("PermissionSaved", "@plasma/schema/permission-saved", PermissionSaved),
  ...namespaceTypes("Plugin", "@plasma/schema/plugin", Plugin),
  ...namespaceTypes("Project", "@plasma/schema/project", Project),
  ...namespaceTypes("Worktree", "@plasma/schema/worktree", Worktree),
  ...namespaceTypes("PromptInput", "@plasma/schema/prompt-input", PromptInput),
  ...namespaceTypes("Provider", "@plasma/schema/provider", Provider),
  ...namespaceTypes("Pty", "@plasma/schema/pty", Pty),
  ...namespaceTypes("PtyTicket", "@plasma/schema/pty-ticket", PtyTicket),
  ...namespaceTypes("Question", "@plasma/schema/question", Question),
  ...namespaceTypes("Reference", "@plasma/schema/reference", Reference),
  ...namespaceTypes("Session", "@plasma/schema/session", Session),
  ...namespaceTypes("SessionMessage", "@plasma/schema/session-message", SessionMessage),
  ...namespaceTypes("SessionInbox", "@plasma/schema/session-inbox", SessionInbox),
  ...namespaceTypes("Shell", "@plasma/schema/shell", Shell),
  ...namespaceTypes("Skill", "@plasma/schema/skill", Skill),
  typeReference("Theme.Entry", "@plasma/schema/theme", Theme.Entry),
  typeReference("Theme.Invalid", "@plasma/schema/theme", Theme.Invalid),
  typeReference("Theme.List", "@plasma/schema/theme", Theme.List),
  ...namespaceTypes("Vcs", "@plasma/schema/vcs", Vcs),
  ...namespaceTypes("WebSearch", "@plasma/schema/websearch", WebSearch),
  ...namespaceTypes("Wiki", "@plasma/schema/wiki", Wiki),
  typeReference("Prompt", "@plasma/schema/prompt", Prompt),
  typeReference("PromptMention", "@plasma/schema/prompt", PromptMention),
  typeReference("FileAttachment", "@plasma/schema/prompt", FileAttachment),
  typeReference("AgentAttachment", "@plasma/schema/prompt", AgentAttachment),
  typeReference("AbsolutePath", "@plasma/schema/schema", AbsolutePath),
  typeReference("PositiveInt", "@plasma/schema/schema", PositiveInt),
  typeReference("RelativePath", "@plasma/schema/schema", RelativePath),
]

await Effect.runPromise(
  Effect.all(
    [
      write(
        emitPromise(promiseContract, {
          mutableOutputs: true,
          typeAliases: { SessionEventDurable: "SessionEventDurableLog" },
        }),
        fileURLToPath(new URL("../src/promise/generated", import.meta.url)),
      ),
      write(
        emitEffectImported(effectContract, {
          module: "../../contract",
          api: "ClientApi",
          shapeModule: "../api/api.js",
          streamOutputDecoders: {
            "session.log": {
              schema: "SessionLogItem",
              import: 'import { SessionLogItem } from "@plasma/protocol/groups/session"',
            },
          },
        }),
        fileURLToPath(new URL("../src/effect/generated", import.meta.url)),
      ),
      write(
        emitEffectShape(effectContract, {
          typeReferences: effectTypeReferences,
          outputTypes: {
            "event.subscribe": {
              name: "PlasmaEvent",
              import: 'import type { PlasmaEvent } from "@plasma/protocol/groups/event"',
            },
            "session.log": {
              name: "SessionEvent.DurableLogEvent | EventLog.Synced",
              import:
                'import type { SessionEvent } from "@plasma/schema/session-event"\nimport type { EventLog } from "@plasma/schema/event-log"',
            },
          },
        }),
        fileURLToPath(new URL("../src/effect/api", import.meta.url)),
      ),
    ],
    { concurrency: 3, discard: true },
  ).pipe(Effect.provide(NodeFileSystem.layer)),
)

function namespaceTypes(namespace: string, module: string, values: object) {
  return Object.entries(values).flatMap(([name, schema]) =>
    Schema.isSchema(schema) ? [typeReference(`${namespace}.${name}`, module, schema)] : [],
  )
}

function typeReference(name: string, module: string, schema: Schema.Top) {
  return {
    schema,
    name,
    import: `import type { ${name.split(".")[0]} } from ${JSON.stringify(module)}`,
  }
}
