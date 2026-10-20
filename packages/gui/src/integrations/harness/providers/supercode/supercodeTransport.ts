import { Supercode, isRepoSetStartError, isWorktreeError } from "@supercode/client"
import type {
  BrowserNavigated,
  BrowserPage,
  BrowserScreenshot,
  BrowserStatus,
  ChannelInfo,
  CodeviewAckInput,
  CodeviewCommand,
  ChannelPost,
  ChannelSummary,
  ConfigUpdateSafeSettingsInput,
  AgentInfo,
  ConfigSettingsSummary,
  MailboxInfo,
  LspCapability,
  LspQueryInput,
  LspResult,
  McpAddInput,
  McpServer,
  PresentationDescriptor,
  PresentationOutcome,
  SessionContextBreakdownOutput,
  ReportEnduranceInput,
  SessionInfo,
  SessionNativeImportPreview,
  SessionNativeImportSource,
  SessionMessageInfo,
  WorkflowDefinition,
  WorkflowDesign,
  WorkflowDetail,
  WorkflowRun1,
  SessionMetadata,
  SkillRoot,
  WikiContent,
  WikiIndex,
  ThemeList,
  ExtensionEntry,
  CspProvider,
} from "@supercode/client"
import type { PtySocket } from "../../../../features/terminal/model/ptyStream"
import { SessionGoal } from "@supercode/schema/session-goal"
import type { HarnessEvent } from "../../core/types"
import type { WorkerSource } from "../../../../features/orchestration/model/workerTree"
import {
  resolveSupercodeEndpoint,
  sameSupercodeEndpoint,
  supercodeAuthorization,
  type SupercodeEndpoint,
} from "./supercodeEndpoint"

type SupercodeConnectionStatus = "disconnected" | "connecting" | "connected" | "unavailable"
export type SupercodeFollowState = "live" | "reconnecting" | "stale" | "offline"
export type SupercodeWatermarks = {
  get(sessionID: string): number | undefined
  set(sessionID: string, seq: number): void
}
export const SUPERCODE_CONNECTION_CHANGE_EVENT = "supercode:server-connection-change"

function notifyConnectionChange() {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(SUPERCODE_CONNECTION_CHANGE_EVENT))
}

export type SupercodeCatalog = {
  providers: { id: string; name: string; models: string[] }[]
  models: { id: string; name: string; providerID: string; variants: string[]; contextWindow?: number }[]
  defaultModel?: { id: string; providerID: string; variant?: string }
}

export type WorkerTranscript = { session: SessionInfo; messages: SessionMessageInfo[] }

export type SupercodeContextInspection = Omit<SessionContextBreakdownOutput, "omitted"> & {
  omitted: { server: string; status: SessionContextBreakdownOutput["omitted"][number]["status"] }[]
}

export type WorkerSnapshot = { sources: WorkerSource[]; running: string[]; approvals: string[] }

export type SupercodeSkill = { id: string; name: string; description: string; path: string }

export function supercodeLocation(directory?: string) {
  return directory ? { location: { directory } } : {}
}

type SupercodeRepoSetMember = { projectID: string; branch?: string }
export type SupercodeRepoSet = { id: string; name: string; members: SupercodeRepoSetMember[] }
export type SupercodeRepoTask = {
  id: string
  setID: string
  name: string
  members: { projectID: string; directory: string; branch?: string }[]
}
type SupercodeRepoTaskStart =
  | { kind: "started"; task: SupercodeRepoTask }
  | { kind: "failed"; projectID: string; message: string; rolledBack: string[]; rollbackFailed: string[] }

export type SupercodeTerminal = { id: string; sessionID: string; title: string; cwd: string; running: boolean }

export type SupercodeTerminalsApi = {
  list(sessionID: string): Promise<SupercodeTerminal[]>
  snapshot(ptyID: string): Promise<{ size: { cols: number; rows: number }; tail: number; checkpoint: string }>
  attach(input: { ptyID: string; cursor: number; attachmentID: string; takeover: boolean }): Promise<PtySocket>
}

export type SupercodeMailboxTree = { data: MailboxInfo[]; names: Record<string, string> }

export type SupercodeConversationsApi = {
  rootSessions(directory?: string): Promise<{ id: string; title?: string }[]>
  channels(sessionID: string): Promise<ChannelSummary[]>
  mailboxTree(sessionID: string): Promise<SupercodeMailboxTree>
  posts(input: { sessionID: string; channelID: string; last?: number }): Promise<ChannelPost[]>
  markRead(input: { sessionID: string; channelID: string }): Promise<void>
  members(input: { sessionID: string; channelID: string }): Promise<string[]>
  post(input: {
    sessionID: string
    channelID: string
    id: string
    text: string
    replyTo?: string
  }): Promise<ChannelPost>
  createChannel(input: { sessionID: string; name: string; topic?: string }): Promise<ChannelInfo>
  deleteChannel(input: { sessionID: string; channelID: string }): Promise<void>
  watch(signal: AbortSignal, onEvent: (type: string) => void): Promise<void>
}

type SupercodePresentationAct = {
  sessionID: string
  descriptorID: string
  version: number
  revision: number
  actionID: string
  clientKey: string
}

export type SupercodeWorkflowAction = "pause" | "resume" | "retry" | "cancel"

export type SupercodeMcpAction = "connect" | "disconnect" | "remove"

type SupercodePermission = {
  id: string
  sessionID: string
  action: string
  resources: string[]
  message?: string
}

export type SupercodeForm = {
  id: string
  title: string
  metadata?: Record<string, unknown>
  fields: {
    key: string
    type: string
    title?: string
    description?: string
    custom?: boolean
    required?: boolean
    options?: { value: string; label: string; description?: string }[]
  }[]
}

type FormID = Parameters<ReturnType<typeof Supercode.make>["session"]["form"]["cancel"]>[0]["formID"]

/** Injectable so the adapter can be tested against a stub instead of a live server. */
export type SupercodeTransport = {
  status(): SupercodeConnectionStatus
  terminals: SupercodeTerminalsApi
  /** Resolves the current endpoint, connecting when one is available. */
  connect(): Promise<SupercodeConnectionStatus>
  disconnect(): Promise<void>
  catalog(directory?: string): Promise<SupercodeCatalog>
  skills(directory?: string): Promise<SupercodeSkill[]>
  agents(directory?: string): Promise<AgentInfo[]>
  saveAgent(input: {
    directory: string
    sessionID: string
    id: string
    scope: "project" | "global"
    description?: string
  }): Promise<AgentInfo>
  updateAgent(input: { directory: string; id: string; description: string }): Promise<AgentInfo>
  skillRoots(directory?: string): Promise<SkillRoot[]>
  contextBreakdown(sessionID: string): Promise<SupercodeContextInspection>
  mcp(directory?: string): Promise<McpServer[]>
  mcpAct(directory: string, server: string, action: SupercodeMcpAction): Promise<void>
  mcpAdd(directory: string, server: string, config: McpAddInput["config"]): Promise<void>
  mcpAuth(directory: string, integrationID: string, open: (url: string) => Promise<void>): Promise<void>
  reportEndurance(
    directory: string,
    input: Omit<ReportEnduranceInput, "location">,
  ): Promise<{ ref: string; title: string }>
  lspCapabilities(directory: string, file: string): Promise<LspCapability>
  lspQuery(directory: string, input: Omit<LspQueryInput, "location">, signal?: AbortSignal): Promise<LspResult>
  wikiList(directory: string): Promise<WikiIndex>
  wikiRead(directory: string, path: string): Promise<WikiContent>
  codeViewAck(directory: string, ack: CodeviewAckInput): Promise<void>
  watchCodeView(signal: AbortSignal, onCommand: (command: CodeviewCommand) => void): Promise<void>
  themes(): Promise<ThemeList>
  extensions(): Promise<ExtensionEntry[]>
  setExtensionEnabled(id: string, enabled: boolean): Promise<ExtensionEntry>
  setExtensionGrant(
    id: string,
    permission: ExtensionEntry["requested"][number],
    granted: boolean,
  ): Promise<ExtensionEntry>
  uninstallExtension(id: string): Promise<void>
  settings(directory?: string): Promise<ConfigSettingsSummary>
  updateSettings(patch: ConfigUpdateSafeSettingsInput): Promise<void>
  csp(directory?: string): Promise<CspProvider[]>
  projects(): Promise<{ id: string; canonical: string; sandboxes: string[]; name?: string; setup?: string }[]>
  worktrees(projectID: string): Promise<string[]>
  changes(directory: string): Promise<string[]>
  sessionCount(directory: string): Promise<number>
  removeWorktree(input: { projectID: string; directory: string; force: boolean }): Promise<"removed" | "force-required">
  branches(directory: string): Promise<string[]>
  createWorktree(input: {
    projectID: string
    from?: string
    branch?: string
    directory?: string
    name?: string
    setup: boolean
  }): Promise<string>
  setSetupCommand(projectID: string, command: string): Promise<void>
  repoSets(): Promise<SupercodeRepoSet[]>
  createRepoSet(input: { name: string; members: SupercodeRepoSetMember[] }): Promise<SupercodeRepoSet>
  removeRepoSet(setID: string): Promise<void>
  startRepoTask(input: { setID: string; name?: string; setup?: boolean }): Promise<SupercodeRepoTaskStart>
  repoTasks(): Promise<SupercodeRepoTask[]>
  removeRepoTask(taskID: string): Promise<void>
  sessionTranscript(sessionID: string): Promise<{ session: SessionInfo; messages: SessionMessageInfo[] }>
  nativePreview(input: { source: SessionNativeImportSource; content: string }): Promise<SessionNativeImportPreview>
  nativeImport(input: {
    source: SessionNativeImportSource
    content: string
    directory: string
  }): Promise<{ session: SessionInfo; deduped: boolean }>
  sessionModel(sessionID: string): Promise<{ id: string; providerID: string; variant?: string } | undefined>
  switchModel(input: { sessionID: string; model: { id: string; providerID: string; variant?: string } }): Promise<void>
  sessionUltracode(sessionID: string): Promise<boolean>
  setSessionUltracode(sessionID: string, on: boolean): Promise<void>
  browserStatus(): Promise<BrowserStatus>
  browserPages(sessionID: string): Promise<BrowserPage[]>
  browserNavigate(sessionID: string, input: { url: string; tabId?: number }): Promise<BrowserNavigated>
  browserScreenshot(sessionID: string, input: { tabId?: number }): Promise<BrowserScreenshot>
  workflowDefinitions(sessionID: string): Promise<WorkflowDefinition[]>
  workflowRuns(sessionID: string): Promise<WorkflowRun1[]>
  recentWorkflowRuns(sessionID?: string, limit?: number): Promise<WorkflowRun1[]>
  workflowDetail(runID: string): Promise<WorkflowDetail>
  startWorkflow(input: {
    sessionID: string
    workflow: string
    input?: string
    script?: string
    path?: string
  }): Promise<WorkflowRun1>
  controlWorkflow(runID: string, action: SupercodeWorkflowAction): Promise<WorkflowRun1>
  saveWorkflow(input: { runID: string; name?: string; scope?: "project" | "global" }): Promise<WorkflowDefinition>
  workflowDesigns(sessionID: string): Promise<WorkflowDesign[]>
  saveWorkflowDesign(input: {
    sessionID: string
    design: WorkflowDesign
    scope?: "project" | "global"
    expectedRevision?: number
  }): Promise<WorkflowDesign>
  reviseWorkflowDesign(input: {
    sessionID: string
    instruction: string
    design?: WorkflowDesign
    name?: string
  }): Promise<WorkflowDesign>
  createSession(input: {
    title?: string
    directory: string
    model?: { id: string; providerID: string; variant?: string }
    agent?: string
  }): Promise<{ id: string }>
  forkSession(input: { sessionID: string; before: string }): Promise<{ id: string }>
  prompt(input: { sessionID: string; text: string; id?: string; skills?: readonly string[] }): Promise<void>
  sessionGoal(sessionID: string): Promise<SessionGoal.Info | undefined>
  interrupt(sessionID: string): Promise<void>
  workerSnapshot(rootID: string): Promise<WorkerSnapshot | null>
  presentation(sessionID: string): Promise<PresentationDescriptor>
  presentationAct(input: SupercodePresentationAct): Promise<PresentationOutcome>
  workerTranscript(sessionID: string): Promise<WorkerTranscript | null>
  markViewed(sessionID: string, idle: number): Promise<void>
  compact(sessionID: string): Promise<void>
  conversations: SupercodeConversationsApi
  sessionMetadata(sessionID: string): Promise<SessionMetadata>
  updateMetadata(input: { sessionID: string; metadata: SessionMetadata }): Promise<void>
  synthetic(input: { sessionID: string; text: string; description?: string; metadata?: SessionMetadata }): Promise<void>
  permissions(sessionID: string): Promise<SupercodePermission[]>
  reply(input: { sessionID: string; requestID: string; decision: "once" | "always" | "reject" }): Promise<void>
  forms(sessionID: string): Promise<SupercodeForm[]>
  replyForm(input: { sessionID: string; formID: string; answer: Record<string, string | string[]> }): Promise<void>
  cancelForm(input: { sessionID: string; formID: string }): Promise<void>
  /** Durable, replayable activity for one session. `onSettled` fires when a turn ends. */
  follow(
    sessionID: string,
    signal: AbortSignal,
    onEvent: (event: HarnessEvent) => void,
    onSettled?: () => void,
    onReady?: () => void,
    onState?: (state: SupercodeFollowState) => void,
  ): Promise<void>
}

function withSlash(url: string) {
  return url.endsWith("/") ? url : `${url}/`
}

export function createSupercodeTransport(options?: {
  resolveEndpoint?: () => Promise<SupercodeEndpoint | null>
  headers?: (endpoint: SupercodeEndpoint) => Record<string, string>
  retry?: { max?: number; delayMs?: (n: number) => number }
  watermarks?: SupercodeWatermarks
}): SupercodeTransport {
  let endpoint: SupercodeEndpoint | null = null
  let client: ReturnType<typeof Supercode.make> | null = null
  let status: SupercodeConnectionStatus = "disconnected"
  let connecting: Promise<SupercodeConnectionStatus> | null = null
  const followers = new Set<AbortController>()

  const ensureClient = async () => {
    const resolved =
      options?.resolveEndpoint !== undefined
        ? await options.resolveEndpoint()
        : (await resolveSupercodeEndpoint()).endpoint
    if (!resolved) {
      const hadEndpoint = endpoint !== null
      status = "unavailable"
      client = null
      endpoint = null
      if (hadEndpoint) notifyConnectionChange()
      return null
    }
    if (client && sameSupercodeEndpoint(endpoint, resolved)) return client
    const changedEndpoint = endpoint !== null
    endpoint = resolved
    client = Supercode.make({
      baseUrl: resolved.url,
      headers: (options?.headers ?? supercodeAuthorization)(resolved),
    })
    if (changedEndpoint) notifyConnectionChange()
    return client
  }

  const required = async () => {
    const ensured = await ensureClient()
    if (!ensured) throw new Error("No Supercode server is connected")
    return ensured
  }

  const conversations: SupercodeConversationsApi = {
    async rootSessions(directory) {
      const res = await (await required()).session.list({ ...(directory ? { directory } : {}), limit: 100 })
      return res.data.filter((item) => !item.parentID).map((item) => ({ id: item.id, title: item.title }))
    },
    async channels(sessionID) {
      return [...(await (await required()).channel.list({ sessionID }))]
    },
    async mailboxTree(sessionID) {
      const res = await (await required()).mailbox.tree({ sessionID })
      return { data: [...res.data], names: { ...res.names } }
    },
    async posts(input) {
      return [...(await (await required()).channel.read(input))]
    },
    async markRead(input) {
      await (await required()).channel.read(input)
    },
    async members(input) {
      return [...(await (await required()).channel.members(input))]
    },
    async post(input) {
      return (await (await required()).channel.post(input)).post
    },
    async createChannel(input) {
      return (await required()).channel.create(input)
    },
    async deleteChannel(input) {
      await (await required()).channel.delete(input)
    },
    async watch(signal, onEvent) {
      const ensured = await required()
      for await (const item of ensured.event.subscribe({ signal })) {
        if (signal.aborted) return
        onEvent(item.type)
      }
    },
  }

  const terminals: SupercodeTerminalsApi = {
    async list(sessionID) {
      return (await (await required()).experimental.persistentPty.list({ sessionID })).map((item) => ({
        id: item.id,
        sessionID: item.sessionID,
        title: item.title,
        cwd: item.cwd,
        running: item.status === "running",
      }))
    },
    async snapshot(ptyID) {
      const snap = await (await required()).experimental.persistentPty.snapshot({ ptyID })
      return { size: snap.info.size, tail: snap.info.output.tail, checkpoint: snap.checkpoint }
    },
    async attach(input) {
      const api = await required()
      if (!endpoint) throw new Error("No Supercode server is connected")
      const token = await api.experimental.persistentPty.connectToken({
        ptyID: input.ptyID,
        "x-supercode-ticket": "1",
      })
      const url = new URL(
        `api/experimental/persistent-pty/${encodeURIComponent(input.ptyID)}/connect`,
        withSlash(endpoint.url),
      )
      url.searchParams.set("ticket", token.ticket)
      url.searchParams.set("cursor", String(input.cursor))
      url.searchParams.set("attachment_id", input.attachmentID)
      url.searchParams.set("takeover", String(input.takeover))
      url.searchParams.set("input_protocol", "1")
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:"
      const socket = new WebSocket(url)
      socket.binaryType = "arraybuffer"
      return socket
    },
  }

  const transport: SupercodeTransport = {
    status: () => status,
    terminals,
    conversations,
    connect() {
      if (connecting) return connecting
      const pending = (async (): Promise<SupercodeConnectionStatus> => {
        const previous = status
        status = "connecting"
        try {
          const ensured = await ensureClient()
          if (!ensured) return "unavailable"
          await ensured.server.info()
          status = "connected"
          if (previous !== status) notifyConnectionChange()
          return "connected"
        } catch {
          status = "unavailable"
          if (previous !== status) notifyConnectionChange()
          return "unavailable"
        }
      })()
      connecting = pending
      void pending.finally(() => {
        if (connecting === pending) connecting = null
      })
      return pending
    },
    async disconnect() {
      for (const follower of followers) follower.abort()
      followers.clear()
      client = null
      endpoint = null
      status = "disconnected"
      notifyConnectionChange()
    },
    async catalog(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const input = supercodeLocation(directory)
      const result = (await ensured.model.safeCatalog(input)).data
      return {
        providers: result.providers.map((provider) => ({
          ...provider,
          models: result.models.filter((model) => model.providerID === provider.id).map((model) => model.id),
        })),
        models: result.models,
        ...(result.defaultModel ? { defaultModel: result.defaultModel } : {}),
      }
    },
    async themes() {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.theme.list()
    },
    async extensions() {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.extension.list()
    },
    async setExtensionEnabled(id, enabled) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.extension.enabled({ id, enabled })
    },
    async setExtensionGrant(id, permission, granted) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const input = { id, permissions: [permission] }
      return granted ? ensured.extension.grant(input) : ensured.extension.revoke(input)
    },
    async uninstallExtension(id) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.extension.uninstall({ id })
    },
    async settings(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.config.safeSettings(supercodeLocation(directory))
    },
    async csp(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.csp.list(supercodeLocation(directory))).data
    },
    async skills(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.skill.list(supercodeLocation(directory))).data.map((skill) => ({
        id: skill.id,
        name: skill.name,
        description: skill.description ?? "",
        path: skill.path,
      }))
    },
    async agents(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.agent.list(supercodeLocation(directory))).data
    },
    async saveAgent(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (
        await ensured.agent.save({
          sessionID: input.sessionID,
          id: input.id,
          scope: input.scope,
          ...(input.description ? { description: input.description } : {}),
          ...supercodeLocation(input.directory),
        })
      ).data
    },
    async updateAgent(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (
        await ensured.agent.update({
          agentID: input.id,
          description: input.description,
          ...supercodeLocation(input.directory),
        })
      ).data
    },
    async skillRoots(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.skill.roots(supercodeLocation(directory))).data
    },
    async contextBreakdown(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const breakdown = await ensured.session.contextBreakdown({ sessionID })
      return {
        ...breakdown,
        omitted: breakdown.omitted.map((server) => ({ server: server.server, status: server.status })),
      }
    },
    async mcp(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      // MCP startup/auth failures may contain response bodies or resolved config.
      // Keep only status metadata in browser state; never pass raw errors to views.
      return (await ensured.mcp.list(supercodeLocation(directory))).data.map((server) => ({
        ...server,
        status:
          server.status.status === "failed" || server.status.status === "needs_auth"
            ? { status: server.status.status, error: "See the server CLI for details" }
            : server.status.status === "pending"
              ? { status: "pending" as const, ...(server.status.attempt ? { attempt: server.status.attempt } : {}) }
              : server.status,
      }))
    },
    async lspCapabilities(directory, file) {
      return (await (await required()).lsp.capabilities({ file, ...supercodeLocation(directory) })).data
    },
    async lspQuery(directory, input, signal) {
      const ensured = await required()
      return (await ensured.lsp.query({ ...input, ...supercodeLocation(directory) }, signal ? { signal } : undefined))
        .data
    },
    async wikiList(directory) {
      return (await (await required()).wiki.list(supercodeLocation(directory))).data
    },
    async wikiRead(directory, path) {
      return (await (await required()).wiki.read({ path, ...supercodeLocation(directory) })).data
    },
    async codeViewAck(directory, ack) {
      await (await required()).codeview.ack({ ...ack, ...supercodeLocation(directory) })
    },
    async watchCodeView(signal, onCommand) {
      const ensured = await required()
      for await (const item of ensured.event.subscribe({ signal })) {
        if (signal.aborted) return
        if (item.type === "codeview.command") onCommand(item)
      }
    },
    async mcpAct(directory, server, action) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const req = { server, ...supercodeLocation(directory) }
      if (action === "connect") return ensured.mcp.connect(req)
      if (action === "disconnect") return ensured.mcp.disconnect(req)
      return ensured.mcp.remove(req)
    },
    async mcpAdd(directory, server, config) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.mcp.add({ server, config, ...supercodeLocation(directory) })
    },
    async mcpAuth(directory, integrationID, open) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const loc = supercodeLocation(directory)
      const method = (await ensured.integration.get({ integrationID, ...loc })).data.methods.find(
        (m) => m.type === "oauth",
      )
      if (!method) throw new Error("This server does not support sign-in")
      const attempt = (await ensured.integration.oauth.connect({ integrationID, methodID: method.id, ...loc })).data
      if (attempt.mode === "code") throw new Error("This server needs a sign-in code, which is not supported here")
      await open(attempt.url)
      for (;;) {
        await new Promise((resolve) => setTimeout(resolve, 1000))
        const res = (await ensured.integration.oauth.status({ integrationID, attemptID: attempt.attemptID, ...loc }))
          .data
        if (res.status === "complete") return
        if (res.status === "failed") throw new Error(res.message)
        if (res.status === "expired") throw new Error("Sign-in expired. Try again.")
      }
    },
    async reportEndurance(directory, input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.report.endurance({ ...input, ...supercodeLocation(directory) })).data
    },
    async updateSettings(patch) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.config.updateSafeSettings(patch)
    },
    async projects() {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.project.list()).map((item) => ({
        id: item.id,
        canonical: item.canonical,
        sandboxes: item.sandboxes,
        ...(item.name ? { name: item.name } : {}),
        ...(item.commands?.start ? { setup: item.commands.start } : {}),
      }))
    },
    async worktrees(projectID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.worktree.list({ projectID })).map((item) => item.directory)
    },
    async changes(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.vcs.status(supercodeLocation(directory))).data.map((item) => item.file)
    },
    async sessionCount(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.list({ directory, limit: 200 })).data.filter((item) => !item.time.archived).length
    },
    async removeWorktree(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      try {
        await ensured.worktree.remove(input)
        return "removed"
      } catch (err) {
        if (isWorktreeError(err) && err.data.forceRequired) return "force-required"
        throw err
      }
    },
    async branches(directory) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.vcs.branch.list(supercodeLocation(directory))).data
    },
    async createWorktree(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.worktree.create(input)).directory
    },
    async setSetupCommand(projectID, command) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.project.update({ projectID, commands: { start: command } })
    },
    async repoSets() {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.repoSet.list()).map((item) => ({ ...item, members: [...item.members] }))
    },
    async createRepoSet(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const made = await ensured.repoSet.create(input)
      return { ...made, members: [...made.members] }
    },
    async removeRepoSet(setID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.repoSet.remove({ setID })
    },
    async startRepoTask(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      try {
        const task = await ensured.repoSet.start(input)
        return { kind: "started", task: { ...task, members: [...task.members] } }
      } catch (err) {
        if (!isRepoSetStartError(err)) throw err
        return {
          kind: "failed",
          projectID: err.projectID,
          message: err.message,
          rolledBack: [...err.rolledBack],
          rollbackFailed: [...err.rollbackFailed],
        }
      }
    },
    async repoTasks() {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.repoSet.task.list()).map((item) => ({ ...item, members: [...item.members] }))
    },
    async removeRepoTask(taskID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.repoSet.task.remove({ taskID })
    },
    async sessionTranscript(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.get({ sessionID })
      // Private request context must never be fetched through general System,
      // skill or reasoning messages, even if the caller later filters them.
      const pages = await Promise.all(
        (["user", "assistant"] as const).map(async (type) => {
          const messages: SessionMessageInfo[] = []
          let cursor: string | undefined
          do {
            const page = await ensured.message.list({
              sessionID,
              type,
              limit: 200,
              ...(cursor ? { cursor } : { order: "asc" }),
            })
            messages.push(...page.data)
            cursor = page.cursor.next ?? undefined
          } while (cursor)
          return messages
        }),
      )
      const messages = pages.flat().sort((a, b) => a.time.created - b.time.created || a.id.localeCompare(b.id))
      return { session, messages }
    },
    async nativePreview(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.session.nativePreview(input)
    },
    async nativeImport(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.session.nativeImport({
        source: input.source,
        content: input.content,
        location: { directory: input.directory },
      })
    },
    async sessionModel(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.get({ sessionID })).model
    },
    async switchModel(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.switchModel(input)
    },
    async sessionUltracode(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.get({ sessionID })).metadata?.ultracode === true
    },
    async setSessionUltracode(sessionID, on) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.get({ sessionID })
      await ensured.session.update({ sessionID, metadata: { ...session.metadata, ultracode: on } })
    },
    async browserStatus() {
      return (await required()).browser.status()
    },
    async browserPages(sessionID) {
      return (await required()).browser.page.list({ sessionID })
    },
    async browserNavigate(sessionID, input) {
      return (await required()).browser.navigate({ sessionID, ...input })
    },
    async browserScreenshot(sessionID, input) {
      return (await required()).browser.screenshot({ sessionID, ...input })
    },
    async workflowDefinitions(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.definition.list({ sessionID })
    },
    async workflowRuns(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.list({ sessionID })
    },
    async recentWorkflowRuns(sessionID, limit) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.recent({ ...(sessionID ? { sessionID } : {}), ...(limit ? { limit } : {}) })
    },
    async workflowDetail(runID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.get({ runID })
    },
    async startWorkflow(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.start(input)
    },
    async controlWorkflow(runID, action) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow[action]({ runID })
    },
    async saveWorkflow(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.save(input)
    },
    async workflowDesigns(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.design.list({ sessionID })
    },
    async saveWorkflowDesign(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.design.save(input)
    },
    async reviseWorkflowDesign(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return ensured.workflow.design.revise(input)
    },
    async createSession(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.create({
        title: input.title,
        location: { directory: input.directory },
        model: input.model ?? null,
        ...(input.agent ? { agent: input.agent } : {}),
      })
      return { id: session.id }
    },
    async forkSession(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const session = await ensured.session.fork({ sessionID: input.sessionID, before: input.before })
      return { id: session.id }
    },
    async prompt(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      // The generated input is flat: the prompt body fields are hoisted beside
      // `sessionID`, and the model belongs to the session, not the prompt.
      await ensured.session.prompt({
        sessionID: input.sessionID,
        id: input.id ?? null,
        text: input.text,
        ...(input.skills?.length ? { skills: input.skills.map((id) => ({ id })) } : {}),
      })
    },
    async sessionMetadata(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return (await ensured.session.get({ sessionID })).metadata ?? {}
    },
    async updateMetadata(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.update(input)
    },
    async synthetic(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.synthetic(input)
    },
    async sessionGoal(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      return SessionGoal.fromMetadata((await ensured.session.get({ sessionID })).metadata)
    },
    async interrupt(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) return
      await ensured.session.interrupt({ sessionID })
    },
    async presentation(sessionID) {
      return (await required()).presentation.get({ sessionID })
    },
    async presentationAct(input) {
      return (await required()).presentation.act(input)
    },
    async workerSnapshot(rootID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      const root = await ensured.session.get({ sessionID: rootID }).catch((err: unknown) => {
        if ((err as { _tag?: string } | null)?._tag === "SessionNotFoundError") return null
        throw err
      })
      if (!root) return null
      const sources: WorkerSource[] = [toWorkerSource(root)]
      const seen = new Set([root.id])
      for (let idx = 0; idx < sources.length; idx++) {
        let cursor: string | undefined
        do {
          const page = await ensured.session.list({
            parentID: sources[idx]!.id,
            limit: 200,
            ...(cursor ? { cursor: cursor as never } : {}),
          })
          for (const info of page.data) {
            if (seen.has(info.id)) continue
            seen.add(info.id)
            sources.push(toWorkerSource(info))
          }
          cursor = page.cursor.next ?? undefined
        } while (cursor)
      }
      const [active, requests] = await Promise.all([ensured.session.active(), ensured.permission.request.list({})])
      return {
        sources,
        running: Object.keys(active),
        approvals: [...new Set((requests.data ?? []).map((req) => req.sessionID))],
      }
    },
    async workerTranscript(sessionID) {
      return transport.sessionTranscript(sessionID).catch((err: unknown) => {
        if ((err as { _tag?: string } | null)?._tag === "SessionNotFoundError") return null
        throw err
      })
    },
    async markViewed(sessionID, idle) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.view({ sessionID, idle })
    },
    async compact(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.compact({ sessionID })
    },
    async permissions(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) return []
      const response = await ensured.permission.request.list({})
      return (response.data ?? [])
        .filter((request) => request.sessionID === sessionID)
        .map((request) => ({
          id: request.id,
          sessionID: request.sessionID,
          action: request.action,
          resources: [...(request.resources ?? [])],
          message: request.message,
        }))
    },
    async reply(input) {
      const ensured = await ensureClient()
      if (!ensured) return
      await ensured.permission.reply({
        sessionID: input.sessionID,
        requestID: input.requestID,
        decision: input.decision,
      })
    },
    async forms(sessionID) {
      const ensured = await ensureClient()
      if (!ensured) return []
      return (await ensured.session.form.list({ sessionID })).map((form) => ({
        id: form.id,
        title: form.title,
        ...(form.metadata ? { metadata: form.metadata } : {}),
        fields: form.fields.map((field) => ({
          key: field.key,
          type: field.type,
          ...(field.title ? { title: field.title } : {}),
          ...(field.description ? { description: field.description } : {}),
          ...("custom" in field && field.custom ? { custom: true } : {}),
          ...("required" in field && field.required ? { required: true } : {}),
          ...("options" in field && field.options ? { options: field.options.map((opt) => ({ ...opt })) } : {}),
        })),
      }))
    },
    async replyForm(input) {
      const ensured = await ensureClient()
      if (!ensured) throw new Error("No Supercode server is connected")
      await ensured.session.form.reply({
        sessionID: input.sessionID,
        formID: input.formID as FormID,
        answer: input.answer,
      })
    },
    async cancelForm(input) {
      const ensured = await ensureClient()
      if (!ensured) return
      await ensured.session.form.cancel({ sessionID: input.sessionID, formID: input.formID as FormID })
    },
    async follow(sessionID, signal, onEvent, onSettled, onReady, onState) {
      const controller = new AbortController()
      followers.add(controller)
      const abort = () => controller.abort()
      signal.addEventListener("abort", abort, { once: true })
      const retry = { max: 5, delayMs: (n: number) => Math.min(250 * 2 ** n, 5000), ...options?.retry }
      const store = options?.watermarks ?? browserWatermarks
      let mark = store.get(sessionID)
      let attempt = 0
      let announced = false
      let gap = false
      const read = async () => {
        const ensured = await ensureClient()
        if (!ensured) return false
        const after = mark !== undefined && mark >= 0 ? { after: mark } : {}
        try {
          for await (const item of ensured.session.log(
            { sessionID, follow: true, ...after },
            { signal: controller.signal },
          )) {
            if (controller.signal.aborted) return true
            if (isSynced(item)) {
              if (mark === undefined || (!announced && mark > (item.seq ?? -1))) {
                if (mark !== undefined) onState?.("stale")
                mark = item.seq ?? -1
                store.set(sessionID, mark)
              }
              if (!announced) {
                announced = true
                onReady?.()
              }
              if (!gap) {
                attempt = 0
                onState?.("live")
              }
              continue
            }
            if (mark === undefined) continue
            const seq = itemSeq(item)
            if (seq !== undefined) {
              if (seq <= mark) continue
              if (mark >= 0 && seq > mark + 1) {
                gap = true
                return true
              }
              mark = seq
              store.set(sessionID, seq)
              attempt = 0
              if (gap) onState?.("live")
              gap = false
            }
            const event = toHarnessEvent(item)
            if (event) onEvent(event)
            if (announced && isTurnSettled(item)) onSettled?.()
          }
          return true
        } catch {
          return false
        }
      }
      try {
        while (!controller.signal.aborted) {
          await read()
          if (controller.signal.aborted) return
          if (attempt >= retry.max) {
            onState?.(gap ? "stale" : "offline")
            throw new Error(
              gap
                ? "The Supercode session log has a gap that could not be resynced"
                : "The Supercode server is unreachable",
            )
          }
          onState?.(gap ? "stale" : "reconnecting")
          await sleep(retry.delayMs(attempt), controller.signal)
          attempt += 1
        }
      } finally {
        signal.removeEventListener("abort", abort)
        followers.delete(controller)
      }
    },
  }
  return transport
}

function toWorkerSource(info: SessionInfo): WorkerSource {
  return {
    id: info.id,
    ...(info.parentID ? { parentID: info.parentID } : {}),
    ...(info.title ? { title: info.title } : {}),
    ...(info.outcome ? { outcome: info.outcome } : {}),
    updated: Number(info.time.updated),
    ...(info.time.idle === undefined ? {} : { idle: Number(info.time.idle) }),
    ...(info.time.viewed === undefined ? {} : { viewed: Number(info.time.viewed) }),
    ...(info.time.archived === undefined ? {} : { archived: Number(info.time.archived) }),
  }
}

/** Maps a durable-log item to a harness event by its `type` tag and `data` payload. */
export function toHarnessEvent(item: unknown): HarnessEvent | null {
  const { type, data } = frame(item)
  if (!type) return null
  if (type === "session.text.delta") {
    const delta = field(data, "delta")
    return delta ? { type: "message.delta", text: delta } : null
  }
  if (type === "session.reasoning.delta") {
    const delta = field(data, "delta")
    return delta ? { type: "reasoning.delta", text: delta } : null
  }
  if (type === "session.text.ended") return { type: "message.completed" }
  if (type === "session.reasoning.ended") return { type: "reasoning.completed" }
  if (type === "session.tool.input.started") {
    const callId = field(data, "id")
    const title = field(data, "name")
    return callId && title ? { type: "tool.started", callId, title, status: "pending" } : null
  }
  if (type === "session.tool.called") {
    const callId = field(data, "id")
    return callId ? { type: "tool.updated", callId, status: "in_progress" } : null
  }
  if (type === "session.tool.success") {
    const callId = field(data, "id")
    return callId ? { type: "tool.updated", callId, status: "completed" } : null
  }
  if (type === "session.tool.failed") {
    const callId = field(data, "id")
    if (!callId) return null
    const detail = structuredError(data)
    return { type: "tool.updated", callId, status: "failed", ...(detail ? { detail } : {}) }
  }
  if (type === "session.retry.scheduled") {
    const attempt = (data as { attempt?: unknown } | undefined)?.attempt
    return {
      type: "status",
      key: "retry",
      text: typeof attempt === "number" ? `Retrying (attempt ${attempt})` : "Retrying",
    }
  }
  if (type === "session.compaction.started") return { type: "status", key: "compaction", text: "Compacting context" }
  if (type === "session.compaction.ended") return { type: "status", key: "compaction", text: "Context compacted" }
  if (type === "session.compaction.failed") {
    return { type: "status", key: "compaction", text: structuredError(data) ?? "Compaction failed" }
  }
  if (type === "session.execution.interrupted") {
    return { type: "status", text: "Interrupted" }
  }
  if (type === "session.execution.failed") {
    return { type: "session.error", message: structuredError(data) ?? "Session execution failed" }
  }
  return null
}

/** True when the item ends a turn: the adapter keeps `sendTurn` pending until then. */
export function isTurnSettled(item: unknown): boolean {
  const { type } = frame(item)
  if (!type) return false
  return (
    type === "session.execution.succeeded" ||
    type === "session.execution.failed" ||
    type === "session.execution.interrupted"
  )
}

const watermarkKey = (sessionID: string) => `supercode:watermark:${sessionID}`

const browserWatermarks: SupercodeWatermarks = {
  get(sessionID) {
    try {
      const raw = globalThis.localStorage?.getItem(watermarkKey(sessionID))
      if (!raw) return undefined
      const val = Number(raw)
      return Number.isInteger(val) && val >= -1 ? val : undefined
    } catch {
      return undefined
    }
  },
  set(sessionID, seq) {
    try {
      globalThis.localStorage?.setItem(watermarkKey(sessionID), String(seq))
    } catch {}
  },
}

function isSynced(item: unknown): item is { type: "log.synced"; seq?: number } {
  return frame(item).type === "log.synced"
}

function itemSeq(item: unknown): number | undefined {
  if (typeof item !== "object" || item === null) return undefined
  const durable = (item as { durable?: { seq?: unknown } }).durable
  return typeof durable?.seq === "number" ? durable.seq : undefined
}

function sleep(ms: number, signal: AbortSignal) {
  return new Promise<void>((resolve) => {
    const t = setTimeout(resolve, ms)
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(t)
        resolve()
      },
      { once: true },
    )
  })
}

function frame(item: unknown): { type: string | null; data: unknown } {
  if (typeof item !== "object" || item === null) return { type: null, data: undefined }
  const type = (item as { type?: unknown }).type
  return { type: typeof type === "string" ? type : null, data: (item as { data?: unknown }).data }
}

function field(data: unknown, key: string): string | null {
  if (typeof data !== "object" || data === null) return null
  const value = (data as Record<string, unknown>)[key]
  return typeof value === "string" && value.length > 0 ? value : null
}

function structuredError(data: unknown): string | null {
  if (typeof data !== "object" || data === null) return null
  const error = (data as { error?: unknown }).error
  if (typeof error === "string") return error
  if (typeof error === "object" && error !== null) {
    const message = (error as { message?: unknown }).message
    if (typeof message === "string") return message
  }
  return null
}
