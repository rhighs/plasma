import type { Plasma } from "./client.js"

export * from "./generated/index.js"
export type { ConfigPublicEntry as ConfigEntry } from "./generated/types.js"
export { Plasma } from "./client.js"
export type {
  AgentApi,
  CommandApi,
  ConfigApi,
  EventApi,
  IntegrationApi,
  ModelApi,
  PluginApi,
  ProviderApi,
  ReferenceApi,
  RpcApi,
  RpcCallOptions,
  RpcClient,
  RpcEventPayload,
  WebSearchApi,
  SessionApi,
  SkillApi,
} from "./api.js"
export type { EventSubscribeOutput as PlasmaEvent } from "./generated/types.js"
export type PlasmaClient = ReturnType<typeof Plasma.make>
