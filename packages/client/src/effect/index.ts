import type { Effect } from "effect"
import type { Plasma } from "./client.js"

export * from "./generated/index.js"
export { Plasma } from "./client.js"
export type {
  AgentApi,
  AppApi,
  CommandApi,
  ConfigApi,
  EventApi,
  IntegrationApi,
  ModelApi,
  PluginApi,
  ProviderApi,
  ReferenceApi,
  RpcApi,
  RpcClient,
  WebSearchApi,
  SessionApi,
  SkillApi,
} from "./api.js"
export { Agent } from "@plasma/schema/agent"
export { Command } from "@plasma/schema/command"
export { Config } from "@plasma/schema/config"
export { Credential } from "@plasma/schema/credential"
export { Event } from "@plasma/schema/event"
export { EventLog } from "@plasma/schema/event-log"
export { FileSystem } from "@plasma/schema/filesystem"
export { Form } from "@plasma/schema/form"
export { Integration } from "@plasma/schema/integration"
export { Location } from "@plasma/schema/location"
export { Model } from "@plasma/schema/model"
export { Permission } from "@plasma/schema/permission"
export { PermissionSaved } from "@plasma/schema/permission-saved"
export { Project } from "@plasma/schema/project"
export { Worktree } from "@plasma/schema/worktree"
export { Vcs } from "@plasma/schema/vcs"
export { Provider } from "@plasma/schema/provider"
export { Pty } from "@plasma/schema/pty"
export { Question } from "@plasma/schema/question"
export { Reference } from "@plasma/schema/reference"
export { WebSearch } from "@plasma/schema/websearch"
export { AbsolutePath, RelativePath } from "@plasma/schema/schema"
export { Session } from "@plasma/schema/session"
export { SessionInbox } from "@plasma/schema/session-inbox"
export { SessionMessage } from "@plasma/schema/session-message"
export { Skill } from "@plasma/schema/skill"
export { Prompt } from "@plasma/schema/prompt"
export { PromptInput } from "@plasma/schema/prompt-input"
export type { PlasmaEvent } from "@plasma/protocol/groups/event"
export type PlasmaClient = Effect.Success<ReturnType<typeof Plasma.make>>
