import { NodeFileSystem } from "@effect/platform-node"
import { compile, emitEffectImported, emitEffectShape, emitPromise, write } from "@supercode/httpapi-codegen"
import { ClientApi, effectOmitEndpoints, groupNames, promiseOmitEndpoints } from "@supercode/protocol/client"
import { Agent } from "@supercode/schema/agent"
import { CodeView } from "@supercode/schema/code-view"
import { Command } from "@supercode/schema/command"
import { Config } from "@supercode/schema/config"
import { Credential } from "@supercode/schema/credential"
import { Event } from "@supercode/schema/event"
import { EventLog } from "@supercode/schema/event-log"
import { FileDiff } from "@supercode/schema/file-diff"
import { FileSystem } from "@supercode/schema/filesystem"
import { Form } from "@supercode/schema/form"
import { InstructionEntry } from "@supercode/schema/instruction-entry"
import { Integration } from "@supercode/schema/integration"
import { Location } from "@supercode/schema/location"
import { Lsp } from "@supercode/schema/lsp"
import { Mcp } from "@supercode/schema/mcp"
import { Model } from "@supercode/schema/model"
import { Permission } from "@supercode/schema/permission"
import { PermissionSaved } from "@supercode/schema/permission-saved"
import { Plugin } from "@supercode/schema/plugin"
import { Project } from "@supercode/schema/project"
import { Worktree } from "@supercode/schema/worktree"
import { AgentAttachment, FileAttachment, Prompt, PromptMention } from "@supercode/schema/prompt"
import { PromptInput } from "@supercode/schema/prompt-input"
import { Provider } from "@supercode/schema/provider"
import { Pty } from "@supercode/schema/pty"
import { PtyTicket } from "@supercode/schema/pty-ticket"
import { Question } from "@supercode/schema/question"
import { Reference } from "@supercode/schema/reference"
import { AbsolutePath, PositiveInt, RelativePath } from "@supercode/schema/schema"
import { Session } from "@supercode/schema/session"
import { SessionMessage } from "@supercode/schema/session-message"
import { SessionInbox } from "@supercode/schema/session-inbox"
import { Shell } from "@supercode/schema/shell"
import { Skill } from "@supercode/schema/skill"
import { Theme } from "@supercode/schema/theme"
import { Vcs } from "@supercode/schema/vcs"
import { WebSearch } from "@supercode/schema/websearch"
import { Wiki } from "@supercode/schema/wiki"
import { Effect, Schema } from "effect"
import { fileURLToPath } from "url"

const promiseContract = compile(ClientApi, { groupNames, omitEndpoints: promiseOmitEndpoints })
const effectContract = compile(ClientApi, { groupNames, omitEndpoints: effectOmitEndpoints })
const effectTypeReferences = [
  ...namespaceTypes("Agent", "@supercode/schema/agent", Agent),
  ...namespaceTypes("CodeView", "@supercode/schema/code-view", CodeView),
  ...namespaceTypes("Command", "@supercode/schema/command", Command),
  ...namespaceTypes("Config", "@supercode/schema/config", Config),
  ...namespaceTypes("Credential", "@supercode/schema/credential", Credential),
  ...namespaceTypes("Event", "@supercode/schema/event", Event),
  ...namespaceTypes("EventLog", "@supercode/schema/event-log", EventLog),
  ...namespaceTypes("FileDiff", "@supercode/schema/file-diff", FileDiff),
  ...namespaceTypes("FileSystem", "@supercode/schema/filesystem", FileSystem),
  ...namespaceTypes("Form", "@supercode/schema/form", Form),
  ...namespaceTypes("InstructionEntry", "@supercode/schema/instruction-entry", InstructionEntry),
  ...namespaceTypes("Integration", "@supercode/schema/integration", Integration),
  typeReference("Location.PublicRef", "@supercode/schema/location", Location.PublicRef),
  typeReference("Location.PublicInfo", "@supercode/schema/location", Location.PublicInfo),
  ...namespaceTypes("Lsp", "@supercode/schema/lsp", Lsp),
  ...namespaceTypes("Mcp", "@supercode/schema/mcp", Mcp),
  ...namespaceTypes("Model", "@supercode/schema/model", Model),
  ...namespaceTypes("Permission", "@supercode/schema/permission", Permission),
  ...namespaceTypes("PermissionSaved", "@supercode/schema/permission-saved", PermissionSaved),
  ...namespaceTypes("Plugin", "@supercode/schema/plugin", Plugin),
  ...namespaceTypes("Project", "@supercode/schema/project", Project),
  ...namespaceTypes("Worktree", "@supercode/schema/worktree", Worktree),
  ...namespaceTypes("PromptInput", "@supercode/schema/prompt-input", PromptInput),
  ...namespaceTypes("Provider", "@supercode/schema/provider", Provider),
  ...namespaceTypes("Pty", "@supercode/schema/pty", Pty),
  ...namespaceTypes("PtyTicket", "@supercode/schema/pty-ticket", PtyTicket),
  ...namespaceTypes("Question", "@supercode/schema/question", Question),
  ...namespaceTypes("Reference", "@supercode/schema/reference", Reference),
  ...namespaceTypes("Session", "@supercode/schema/session", Session),
  ...namespaceTypes("SessionMessage", "@supercode/schema/session-message", SessionMessage),
  ...namespaceTypes("SessionInbox", "@supercode/schema/session-inbox", SessionInbox),
  ...namespaceTypes("Shell", "@supercode/schema/shell", Shell),
  ...namespaceTypes("Skill", "@supercode/schema/skill", Skill),
  typeReference("Theme.Entry", "@supercode/schema/theme", Theme.Entry),
  typeReference("Theme.Invalid", "@supercode/schema/theme", Theme.Invalid),
  typeReference("Theme.List", "@supercode/schema/theme", Theme.List),
  ...namespaceTypes("Vcs", "@supercode/schema/vcs", Vcs),
  ...namespaceTypes("WebSearch", "@supercode/schema/websearch", WebSearch),
  ...namespaceTypes("Wiki", "@supercode/schema/wiki", Wiki),
  typeReference("Prompt", "@supercode/schema/prompt", Prompt),
  typeReference("PromptMention", "@supercode/schema/prompt", PromptMention),
  typeReference("FileAttachment", "@supercode/schema/prompt", FileAttachment),
  typeReference("AgentAttachment", "@supercode/schema/prompt", AgentAttachment),
  typeReference("AbsolutePath", "@supercode/schema/schema", AbsolutePath),
  typeReference("PositiveInt", "@supercode/schema/schema", PositiveInt),
  typeReference("RelativePath", "@supercode/schema/schema", RelativePath),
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
              import: 'import { SessionLogItem } from "@supercode/protocol/groups/session"',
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
              name: "SupercodeEvent",
              import: 'import type { SupercodeEvent } from "@supercode/protocol/groups/event"',
            },
            "session.log": {
              name: "SessionEvent.DurableLogEvent | EventLog.Synced",
              import:
                'import type { SessionEvent } from "@supercode/schema/session-event"\nimport type { EventLog } from "@supercode/schema/event-log"',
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
