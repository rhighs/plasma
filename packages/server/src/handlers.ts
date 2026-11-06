import { Layer } from "effect"
import { GenerateHandler } from "./handlers/generate"
import { ExtensionHandler } from "./handlers/extension"
import { ThemeHandler } from "./handlers/theme"
import { MermaidHandler } from "./handlers/mermaid"
import { MessageHandler } from "./handlers/message"
import { ModelHandler } from "./handlers/model"
import { ProviderHandler } from "./handlers/provider"
import { SessionHandler } from "./handlers/session"
import { PermissionHandler } from "./handlers/permission"
import { CodeViewHandler, LspHandler, WikiHandler } from "./handlers/code-intel"
import { FileSystemHandler } from "./handlers/fs"
import { FormHandler } from "./handlers/form"
import { CommandHandler } from "./handlers/command"
import { SkillHandler } from "./handlers/skill"
import { WatchHandler } from "./handlers/watch"
import { PresentationHandler } from "./handlers/presentation"
import { RpcHandler } from "./handlers/rpc"
import { EventHandler } from "./handlers/event"
import { AgentHandler } from "./handlers/agent"
import { PluginHandler } from "./handlers/plugin"
import { ServerHandler } from "./handlers/server"
import { DebugHandler } from "./handlers/debug"
import { PtyHandler } from "./handlers/pty"
import { PersistentPtyHandler } from "./handlers/persistent-pty"
import { ShellHandler } from "./handlers/shell"
import { ReferenceHandler } from "./handlers/reference"
import { LocationHandler } from "./handlers/location"
import { IntegrationHandler } from "./handlers/integration"
import { WebSearchHandler } from "./handlers/websearch"
import { McpHandler } from "./handlers/mcp"
import { AclpHandler } from "./handlers/aclp"
import { ReportHandler } from "./handlers/report"
import { CredentialHandler } from "./handlers/credential"
import { ProjectHandler } from "./handlers/project"
import { WorktreeHandler } from "./handlers/worktree"
import { RepoSetHandler } from "./handlers/repo-set"
import { VcsHandler } from "./handlers/vcs"
import { EventFeed } from "./event-feed"
import { MigrationHandler } from "./handlers/migration"
import { ConfigHandler } from "./handlers/config"
import { HarnessHandler } from "./handlers/harness"
import { BrowserHandler } from "./handlers/browser"
import { ChannelHandler, MailboxHandler, TaskHandler, TeamHandler, WorkflowHandler } from "./handlers/orchestration"

export const handlers = Layer.mergeAll(
  ServerHandler,
  DebugHandler,
  MigrationHandler,
  LocationHandler,
  AgentHandler,
  PluginHandler,
  SessionHandler,
  MessageHandler,
  ModelHandler,
  GenerateHandler,
  ThemeHandler,
  MermaidHandler,
  ExtensionHandler,
  ProviderHandler,
  IntegrationHandler,
  WebSearchHandler,
  McpHandler,
  AclpHandler,
  ReportHandler,
  CredentialHandler,
  ProjectHandler,
  FormHandler,
  PermissionHandler,
  FileSystemHandler,
  LspHandler,
  WikiHandler,
  CodeViewHandler,
  CommandHandler,
  SkillHandler,
  WatchHandler,
  PresentationHandler,
  RpcHandler,
  EventHandler.pipe(Layer.provide(EventFeed.layer)),
  PtyHandler,
  PersistentPtyHandler,
  ShellHandler,
  ReferenceHandler,
  WorktreeHandler,
  RepoSetHandler,
  VcsHandler,
  ConfigHandler,
  HarnessHandler,
  TaskHandler,
  MailboxHandler,
  ChannelHandler,
  BrowserHandler,
  WorkflowHandler,
  TeamHandler,
)
