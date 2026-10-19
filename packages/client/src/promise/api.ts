import type { Supercode } from "./client.js"

type Client = ReturnType<typeof Supercode.make>

export type { RpcApi, RpcCallOptions, RpcClient, RpcEventPayload } from "./rpc.js"

export type AgentApi = Client["agent"]
export type ChannelApi = Client["channel"]
export type CommandApi = Client["command"]
export type ConfigApi = Client["config"]
export type EventApi = Client["event"]
export type FormApi = Client["form"]
export type GenerateApi = Client["generate"]
export type IntegrationApi = Client["integration"]
export type McpApi = Client["mcp"]
export type ModelApi = Client["model"]
export type PluginApi = Client["plugin"]
export type PermissionApi = Client["permission"]
export type ProviderApi = Client["provider"]
export type ReferenceApi = Client["reference"]
export type WebSearchApi = Client["websearch"]
export type SessionApi = Client["session"]
export type SkillApi = Client["skill"]
export type ThemeApi = Client["theme"]
export type VcsApi = Client["vcs"]
export type WorktreeApi = Client["worktree"]
