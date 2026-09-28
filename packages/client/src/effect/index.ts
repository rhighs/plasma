// TODO: Keep additional network capabilities inside Schema and Protocol as the client grows; /effect must never import
// Core or Server. Preserve these datatype exports so internal model reorganizations do not require caller migrations.
import type { Effect } from "effect"
import type { Supercode } from "./client.js"

export * from "./generated/index"
export { Supercode } from "./client.js"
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
export { Agent } from "@supercode/schema/agent"
export { Command } from "@supercode/schema/command"
export { Config } from "@supercode/schema/config"
export { Credential } from "@supercode/schema/credential"
export { Event } from "@supercode/schema/event"
export { EventLog } from "@supercode/schema/event-log"
export { FileSystem } from "@supercode/schema/filesystem"
export { Form } from "@supercode/schema/form"
export { Integration } from "@supercode/schema/integration"
export { Location } from "@supercode/schema/location"
export { Model } from "@supercode/schema/model"
export { Permission } from "@supercode/schema/permission"
export { PermissionSaved } from "@supercode/schema/permission-saved"
export { Project } from "@supercode/schema/project"
export { Worktree } from "@supercode/schema/worktree"
export { Vcs } from "@supercode/schema/vcs"
export { Provider } from "@supercode/schema/provider"
export { Pty } from "@supercode/schema/pty"
export { Question } from "@supercode/schema/question"
export { Reference } from "@supercode/schema/reference"
export { WebSearch } from "@supercode/schema/websearch"
export { AbsolutePath, RelativePath } from "@supercode/schema/schema"
export { Session } from "@supercode/schema/session"
export { SessionInbox } from "@supercode/schema/session-inbox"
export { SessionMessage } from "@supercode/schema/session-message"
export { Skill } from "@supercode/schema/skill"
export { Prompt } from "@supercode/schema/prompt"
export { PromptInput } from "@supercode/schema/prompt-input"
export type { SupercodeEvent } from "@supercode/protocol/groups/event"
export type SupercodeClient = Effect.Success<ReturnType<typeof Supercode.make>>
