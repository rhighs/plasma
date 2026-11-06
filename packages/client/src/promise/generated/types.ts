export type JsonValue = null | boolean | number | string | Array<JsonValue> | { [key: string]: JsonValue }

export type ServerInfo = { version: string; pid: number; urls: Array<string>; paths: { tmp: string } }

export type LocationPublicInfo = { directory: string; project: { id: string; directory: string; canonical: string } }

export type LocationPublicRef = { directory: string }

export type ModelRef = { id: string; providerID: string; variant?: string }

export type ProviderCompaction = { type: "summary" } | { type: "native" }

export type ProviderTransport = "http" | "websocket"

export type AgentColor = string

export type PermissionEffect = "allow" | "deny" | "ask"

export type AgentProvenance = {
  sessionID: string
  title?: string
  date: string
  agent: string
  parent?: { sessionID: string; agent?: string }
}

export type PluginSource =
  | { type: "builtin" }
  | { type: "package"; target: string; version?: string; outdated?: true; updating?: true }
  | { type: "local"; path: string }
  | { type: "sdk" }

export type PluginFeatures = { server?: true; rpc?: true }

export type PluginState = { status: "active" } | { status: "failed"; error: string; ref?: string }

export type HarnessExecutionKind = "native" | "harness"

export type HarnessProvider = "codex" | "claude"

export type SessionForkBoundary =
  | { type: "empty" }
  | { type: "before"; messageID: string }
  | { type: "through"; messageID: string }

export type MoneyUSD = number

export type TokenUsageInfo = {
  input: number
  output: number
  reasoning: number
  cache: { read: number; write: number }
}

export type SessionMetadata = { [x: string]: JsonValue }

export type SessionResume = { requesterID: string; taskID: string }

export type FileDiffInfo = {
  file: string
  patch: string
  additions: number
  deletions: number
  status: "added" | "deleted" | "modified"
}

export type SessionStatsToolTotals = { calls: number; succeeded: number; failed: number; unfinished: number }

export type SessionStatsToolUsage = {
  name: string
  calls: number
  succeeded: number
  failed: number
  unfinished: number
  durationP50?: number
}

export type SessionStatsActivity = { date: string; steps: number }

export type SessionNativeImportSource = "claude" | "codex"

export type SessionNativeImportCapabilities = { nativeResume: false; contextHandoff: true }

export type SessionMessageAgentSelected = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "agent-switched"
  agent: string
  previous?: string
}

export type PromptBase64 = string

export type PromptFileSource = { type: "inline" } | { type: "uri"; uri: string }

export type PromptMention = { start: number; end: number; text: string }

export type SessionMessageSynthetic = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  text: string
  description?: string
  type: "synthetic"
}

export type SessionMessageSystem = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "system"
  text: string
  description?: string
}

export type SessionMessageSkill = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "skill"
  skill: string
  name: string
  text: string
}

export type SessionMessageShell = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number; completed?: number }
  type: "shell"
  shellID: string
  command: string
  status: "running" | "exited" | "timeout" | "killed"
  exit?: number | "Infinity" | "-Infinity" | "NaN"
  output?: { output: string; cursor: number; size: number; truncated: boolean }
}

export type SessionMessageProviderState = { [x: string]: JsonValue }

export type SessionMessageToolStateStreaming = { status: "streaming"; input: string }

export type SessionMessageToolStateRunning = {
  status: "running"
  input: { [x: string]: JsonValue }
  metadata: { [x: string]: JsonValue }
}

export type ToolTextContent = { type: "text"; text: string }

export type ToolFileContent = { type: "file"; uri: string; mime: string; name?: string | null }

export type SessionStructuredError = { type: string; message: string; status?: number }

export type SessionMessageCompactionRunning = {
  type: "compaction"
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  status: "running"
  reason: "auto" | "manual"
  summary: string
  recent: string
}

export type SessionProviderContextProvenance = {
  providerID: string
  provider: string
  modelID: string
  route: string
  protocol: string
  endpoint: string
}

export type SessionMessageIdle = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "idle"
  outcome: "succeeded" | "failed" | "interrupted"
}

export type SessionActive = { type: "running" }

export type SessionInboxDelivery = "steer" | "queue"

export type SessionInboxSyntheticPayload = { text: string; description?: string; metadata?: { [x: string]: JsonValue } }

export type SessionInboxCompactionPayload = {}

export type SessionContextBreakdownCategory =
  | "system"
  | "instructions"
  | "skills"
  | "conversation"
  | "tool_results"
  | "compaction"
  | "tools"
  | "mcp"
  | "other"

export type InstructionEntryKey = string

export type LocationRef = { directory: string; workspaceID?: string }

export type SessionInboxSyntheticPayload1 = { text: string; description?: string; metadata?: { [x: string]: any } }

export type SessionEventContextReceipt = {
  provider: string
  items: Array<{ id: string; revision?: number }>
  estimated_tokens: number
  omitted: number
  disposition: "included" | "empty" | "skipped"
  reason?: string
}

export type ShellInfo = {
  id: string
  status: "running" | "exited" | "timeout" | "killed"
  command: string
  cwd: string
  shell: string
  file: string
  pid?: number
  exit?: number
  signal?: string
  metadata: { [x: string]: any }
  time: { started: number; completed?: number }
}

export type SessionMessageProviderState1 = { [x: string]: any }

export type ToolFileContent1 = { type: "file"; uri: string; mime: string; name?: string | undefined }

export type SessionMessageToolStateRunning1 = {
  status: "running"
  input: { [x: string]: any }
  metadata: { [x: string]: JsonValue }
}

export type EventLogSynced = { type: "log.synced"; aggregateID: string; seq?: number }

export type SessionInterruptResponse = { interrupted: boolean }

export type SessionRetryResponse = { retried: boolean }

export type FormMetadata = { [x: string]: JsonValue }

export type FormWhen = {
  key: string
  op: "eq" | "neq"
  value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
}

export type FormOption = { value: string; label: string; description?: string }

export type FormExternalField = { key: string; type: "external"; url: string; title?: string; description?: string }

export type FormValue = string | number | "Infinity" | "-Infinity" | "NaN" | boolean | Array<string>

export type HarnessProtocol = "codex-app-server" | "claude-stream-json"

export type HarnessProviderVersion = string

export type HarnessAuthenticationEvidence = "not-preflighted"

export type HarnessProtocolCapability = "conversation-resume" | "interaction-response" | "steer" | "worker-observation"

export type HarnessLifecycle =
  | "ready"
  | "launching"
  | "running"
  | "waiting"
  | "stopping"
  | "settled"
  | "recovery-required"

export type HarnessActions = {
  submit: boolean
  interrupt: boolean
  respond: boolean
  steer?: boolean
  recover: boolean
  retry: boolean
  newRun: boolean
}

export type HarnessFreshness = "initial-sync" | "stale-reconciling" | "fresh" | "replay-failed"

export type HarnessLaunchConfiguration = {
  revision?: string
  executable: "configured" | "provider-default"
  profile: "configured" | "provider-default"
  environment: "minimal-allowlist"
}

export type HarnessPublicProviderConfig = { enabled?: boolean | undefined }

export type HarnessReplayCursor = { sessionID: string; watermark: number }

export type HarnessRun = {
  id: string
  launchID: string
  text: string
  dispatch: "admitted" | "intended" | "acknowledged" | "indeterminate"
  status?: "succeeded" | "failed" | "interrupted"
  reason?: string
}

export type HarnessInteractionState = {
  id: string
  runID: string
  kind: "permission" | "question" | "approval"
  prompt: string
  status: "pending" | "settled" | "cancelled"
  outcome?: "accepted" | "declined"
}

export type HarnessWorkState = {
  id: string
  runID: string
  parentID?: string
  title: string
  status: "running" | "settled" | "failed"
}

export type HarnessTranscript = {
  runID: string
  ordinal: number
  kind: "input" | "output" | "reasoning" | "tool" | "status"
  text: string
}

export type HarnessInteraction = {
  id: string
  runID: string
  kind: "permission" | "question" | "approval"
  prompt: string
}

export type HarnessWork = {
  id: string
  runID: string
  parentID?: string
  title: string
  status: "running" | "settled" | "failed"
}

export type HarnessSteerResponse = { accepted: boolean }

export type HarnessInterruptResponse = { interrupted: boolean }

export type ModelReasoningField = "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})

export type ModelMaxTokensField = "max_completion_tokens" | "max_tokens"

export type ModelCapabilities = { tools: boolean; input: Array<string>; output: Array<string> }

export type MoneyUSDPerMillionTokens = number

export type GenerateTextResponse = { data: { text: string } }

export type ThemeEntry = {
  id: string
  source: "config" | "extension"
  extension?: string | undefined
  modes: Array<"light" | "dark">
  colors: { light?: { [x: string]: string } | undefined; dark?: { [x: string]: string } | undefined }
  issues: Array<string>
}

export type ThemeInvalid = {
  id: string
  source: "config" | "extension"
  extension?: string | undefined
  message: string
}

export type MermaidRun = {
  text: string
  style?: string | undefined
  bold?: boolean | undefined
  italic?: boolean | undefined
}

export type ExtensionEntry = {
  id: string
  name: string
  version: string
  description?: string | undefined
  status: "active" | "disabled" | "needs-grant" | "corrupt" | "incompatible"
  enabled: boolean
  pinned: boolean
  requested: Array<"fs.read" | "fs.write" | "network" | "shell" | "session">
  grants: Array<"fs.read" | "fs.write" | "network" | "shell" | "session">
}

export type ExtensionUninstallResponse = { data: { id: string } }

export type ProviderProbeModel = { id: string; context?: number | "Infinity" | "-Infinity" | "NaN" }

export type IntegrationCommandMethod = { id: string; type: "command"; label: string; command: Array<string> }

export type IntegrationEnvMethod = { type: "env"; names: Array<string> }

export type ConnectionCredentialInfo = { type: "credential"; id: string; label: string; method: "key" | "oauth" }

export type ConnectionEnvInfo = { type: "env"; name: string }

export type IntegrationAttempt = {
  attemptID: string
  url: string
  instructions: string
  mode: "auto" | "code"
  time: { created: number; expires: number }
}

export type IntegrationAttemptStatus =
  | { status: "pending"; time: { created: number; expires: number } }
  | { status: "complete"; time: { created: number; expires: number } }
  | { status: "failed"; message: string; time: { created: number; expires: number } }
  | { status: "expired"; time: { created: number; expires: number } }

export type IntegrationCommandAttempt = { attemptID: string; time: { created: number; expires: number } }

export type IntegrationCommandAttemptStatus =
  | {
      status: "pending"
      message?: string
      time: { created: number | "Infinity" | "-Infinity" | "NaN"; expires: number | "Infinity" | "-Infinity" | "NaN" }
    }
  | {
      status: "complete"
      time: { created: number | "Infinity" | "-Infinity" | "NaN"; expires: number | "Infinity" | "-Infinity" | "NaN" }
    }
  | {
      status: "failed"
      message: string
      time: { created: number | "Infinity" | "-Infinity" | "NaN"; expires: number | "Infinity" | "-Infinity" | "NaN" }
    }
  | {
      status: "expired"
      time: { created: number | "Infinity" | "-Infinity" | "NaN"; expires: number | "Infinity" | "-Infinity" | "NaN" }
    }

export type McpStatusConnected = { status: "connected" }

export type McpStatusPending = { status: "pending"; attempt?: number; error?: string }

export type McpStatusDisabled = { status: "disabled" }

export type McpStatusFailed = { status: "failed"; error: string }

export type McpStatusNeedsAuth = { status: "needs_auth"; error: string }

export type McpResource = { server: string; name: string; uri: string; description?: string; mimeType?: string }

export type McpResourceTemplate = {
  server: string
  name: string
  uriTemplate: string
  description?: string
  mimeType?: string
}

export type AclpState = "idle" | "connected" | "failed"

export type ProjectVcs = string

export type ProjectIcon = { url?: string; override?: string; color?: string }

export type ProjectCommands = { start?: string }

export type ProjectTime = { created: number; updated: number; active: number }

export type PermissionSource = { type: "tool"; messageID: string; id: string }

export type PermissionSavedInfo = {
  id: string
  projectID: string
  action: string
  resource: string
  time: { created: number; updated: number }
}

export type FileSystemEntry = { path: string; type: "file" | "directory" }

export type FileSystemWrite = { path: string }

export type LspCapability = { definition: boolean; references: boolean; symbols: boolean; server?: string }

export type LspItem = { path: string; line: number; character: number; name?: string; text?: string }

export type WikiPage = { path: string; size: number; modified: number }

export type WikiContent = { path: string; content: string; revision: string; modified: number }

export type CommandInfo = { name: string; description?: string }

export type SkillUsage = { loads: number; lastUsedAt?: number; lastSessionID?: string; lastCaller?: "tool" | "user" }

export type SkillRoot = {
  source: string
  type: "directory" | "url"
  status: "loaded" | "missing" | "unreadable" | "unavailable"
  skills: number
}

export type WatchInfo = {
  id: string
  sessionID: string
  command: string
  cwd: string
  pattern?: string
  state: "running" | "paused" | "stopped"
  reason?: string
  idleTimeoutMs: number
  maxRuntimeMs: number
  restarts: number
  injections: number
  maxInjections: number
  workflow?: string
  workflowRuns: number
  matched: number
  suppressed: number
  lastLine?: string
  spool?: string
  started: number
}

export type PresentationFile = { path: string; added: number; removed: number }

export type PresentationAction = { id: "open_diff"; label: string }

export type PresentationOutcome = {
  status: "completed" | "rejected"
  reason?: "stale" | "unknown_descriptor" | "unsupported_version" | "unknown_action"
  revision: number
  duplicate: boolean
  navigation?: { type: "diff"; sessionID: string }
}

export type RpcOutput = { output?: any }

export type CodeViewAnchor = { path: string; line?: number; endLine?: number; revision: string }

export type CodeViewPlacement = "replace" | "split"

export type CodeViewOutcome = "applied" | "deferred" | "rejected"

export type PermissionReply = "once" | "always" | "reject"

export type Pty = {
  id: string
  title: string
  command: string
  args: Array<string>
  cwd: string
  status: "running" | "exited"
  pid: number
  exitCode?: number
}

export type PersistentPtyInfo = {
  id: string
  title: string
  command: string
  args: Array<string>
  cwd: string
  status: "running" | "exited"
  pid: number
  exitCode?: number
  sessionID: string
  foregroundProcess: string | null
  size: { cols: number; rows: number }
  output: { head: number; tail: number }
}

export type FormMetadata1 = { [x: string]: any }

export type FormWhen1 = { key: string; op: "eq" | "neq"; value: string | number | boolean }

export type FormValue1 = string | number | boolean | Array<string>

export type TaskWorktree = { directory: string; branch?: string; base?: string; kept?: boolean }

export type TaskWorkflowRef = { runID: string; stepID: string }

export type MailboxInfo = {
  id: string
  from: string
  to: string
  kind: "message" | "request" | "result" | "event"
  text: string
  payload?: any
  replyTo?: string
  taskID?: string
  time: { created: number; read?: number }
}

export type ChannelInfo = {
  id: string
  rootID: string
  name: string
  topic?: string
  rule: "static" | "team" | "tree"
  ruleRef?: string
  createdBy: string
  seq: number
  time: { created: number; archived?: number }
}

export type ChannelPost = {
  id: string
  channelID: string
  seq: number
  from: string
  text: string
  replyTo?: string
  mentions: Array<string>
  taskID?: string
  time: { created: number }
}

export type WorkflowProjection = { agents: number; tokens: number; projectedTokens: number }

export type WorkflowStep = {
  runID: string
  id: string
  parentID?: string
  kind: "task" | "shell" | "verify" | "approve" | "phase" | "log" | "criterion" | "message" | "step"
  title: string
  state: "pending" | "running" | "waiting" | "completed" | "failed" | "cancelled" | "interrupted"
  attempt: number
  input?: any
  result?: any
  error?: string
  taskID?: string
  index?: number
  phase?: string
  agent?: string
  model?: string
  isolation?: "worktree"
  toolCalls?: number
  lastProgressAt?: number
  cached?: boolean
  attemptReason?: "stalled" | "user-retry" | "throttled"
  skipped?: boolean
  time: { created: number; updated: number; started?: number; completed?: number }
}

export type TeamMember = { name: string; sessionID: string; agent: string }

export type SessionStatus =
  | { type: "idle" }
  | {
      type: "retry"
      attempt: number
      message: string
      action?: { reason: string; provider: string; title: string; message: string; label: string; link?: string }
      next: number
    }
  | { type: "busy" }

export type PtyTicketConnectToken = { ticket: string; expires_in: number }

export type PersistentPtyReadResult = {
  ptyID: string
  title: string
  cwd: string
  foregroundProcess: string | null
  screen: { text: string; cols: number; rows: number; cursor: { x: number; y: number } }
}

export type PersistentPtyHandoff = { directory: string; instanceID: string; ticket: string; expiresAt: number }

export type ShellInfo1 = {
  id: string
  status: "running" | "exited" | "timeout" | "killed"
  command: string
  cwd: string
  shell: string
  file: string
  pid?: number
  exit?: number
  signal?: string
  metadata: { [x: string]: JsonValue }
  time: { started: number; completed?: number }
}

export type ReferenceLocalSource = { type: "local"; path: string }

export type ReferenceGitSource = { type: "git"; repository: string; branch?: string }

export type WorktreeDirectory = { directory: string; strategy?: string }

export type WorktreeInfo = { directory: string }

export type RepoSetMember = { projectID: string; branch?: string }

export type RepoSetTaskMember = { projectID: string; directory: string; branch?: string }

export type VcsBranch = { current?: string; default?: string }

export type VcsBase = { name: string; ref: string; source: "reflog" | "default" }

export type VcsFileStatus = {
  file: string
  additions: number
  deletions: number
  status: "added" | "deleted" | "modified"
}

export type VcsBranchList = Array<string>

export type WebSearchProvider = { id: string; name: string }

export type WebSearchResult = { url: string; title?: string; content?: string; time: { published?: number } }

export type ConfigDatabase = { retention_days?: number; keep_recent_runs?: number; size_warning_mb?: number }

export type McpProtocol = "legacy" | "auto" | "2026-07-28"

export type ConfigWorktree = { directory: string }

export type ConfigHooksHandler = { command: string; matcher?: string; timeout?: number }

export type ConfigCompatClaude = { skills?: boolean; mcp?: boolean }

export type ConfigGoal = { auto_continue?: boolean; auto_complete?: boolean }

export type ConfigWorkflow = {
  verify?: Array<string>
  max_parallel?: number
  max_tasks?: number
  size?: "small" | "medium" | "large" | "unrestricted"
  stall_seconds?: number
  stall_attempts?: number
}

export type HarnessPublicProviderConfig1 = { enabled?: boolean | null }

export type ConfigShellOption = { path: string; name: string; acceptable: boolean }

export type MailboxInfo1 = {
  id: string
  from: string
  to: string
  kind: "message" | "request" | "result" | "event"
  text: string
  payload: JsonValue
  replyTo?: string
  taskID?: string
  time: { created: number; read?: number }
}

export type BrowserExtension = { version?: string; browser?: string }

export type BrowserPage = { id: number; title?: string; url?: string; active: boolean; owner?: string }

export type BrowserNavigated = { tabId: number; url: string; loaded: boolean }

export type BrowserScreenshot = { tabId: number; mime: "image/png"; data: string }

export type WorkflowPhase = { title: string; detail?: string }

export type WorkflowDesignRole = { id: string; name: string; agent?: string; description?: string }

export type WorkflowDesignRepair = { task: string; max: number }

export type WorkflowStep1 = {
  runID: string
  id: string
  parentID?: string
  kind: "task" | "shell" | "verify" | "approve" | "phase" | "log" | "criterion" | "message" | "step"
  title: string
  state: "pending" | "running" | "waiting" | "completed" | "failed" | "cancelled" | "interrupted"
  attempt: number
  input: JsonValue
  result: JsonValue
  error?: string
  taskID?: string
  index?: number
  phase?: string
  agent?: string
  model?: string
  isolation?: "worktree"
  toolCalls?: number
  lastProgressAt?: number
  cached?: boolean
  attemptReason?: "stalled" | "user-retry" | "throttled"
  skipped?: boolean
  time: { created: number; updated: number; started?: number; completed?: number }
}

export type SessionMessageLocationSwitched = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "location-switched"
  projectID?: string
  subpath?: string
  location: LocationPublicRef
  previous?: { location: LocationPublicRef; projectID?: string; subpath?: string } | null
}

export type SessionInboxMovePayload = { projectID: string; subpath?: string; location: LocationPublicRef }

export type V2EventRpc = {
  id: string
  created: number
  metadata?: { [x: string]: any } | undefined
  type: `${"rpc."}${string}`
  location: LocationPublicRef
  data: { [x: string]: any }
}

export type V2EventServerConnected = {
  id: string
  metadata?: { [x: string]: any } | undefined
  location?: LocationPublicRef | undefined
  type: "server.connected"
  data: {}
}

export type ModelCatalog = {
  providers: Array<{ id: string; name: string }>
  models: Array<{ id: string; providerID: string; name: string; variants: Array<string>; contextWindow: number }>
  defaultModel?: ModelRef
}

export type ModelSettings = { compaction?: ProviderCompaction } & { [x: string]: any }

export type ConfigModelSettings = { compaction?: ProviderCompaction } & { [x: string]: JsonValue | null }

export type ProviderSettings = {
  timeout?: number | false
  chunkTimeout?: number
  compaction?: ProviderCompaction
  transport?: ProviderTransport
  discover?: boolean
} & { [x: string]: any }

export type ConfigProviderSettings = {
  timeout?: number | false
  chunkTimeout?: number
  compaction?: ProviderCompaction
  transport?: ProviderTransport
  discover?: boolean
} & { [x: string]: JsonValue | null }

export type PermissionRule = { action: string; resource: string; effect: PermissionEffect }

export type PluginInfo = { id?: string; source: PluginSource; features: PluginFeatures; state: PluginState }

export type HarnessBinding = { provider: HarnessProvider }

export type HarnessConversation = { id: string; provider: HarnessProvider }

export type TaskUsage = { cost: MoneyUSD; tokens: TokenUsageInfo }

export type SessionRevert = {
  messageID: string
  partID?: string
  snapshot?: string
  files?: Array<FileDiffInfo>
  conflicts?: Array<string>
}

export type SessionStatsTools =
  | { mode: "none" }
  | { mode: "summary"; totals: SessionStatsToolTotals }
  | { mode: "detail"; totals: SessionStatsToolTotals; usage: Array<SessionStatsToolUsage> }

export type SessionStatsModelUsage = { model: ModelRef; steps: number; tokens: TokenUsageInfo; cost: MoneyUSD }

export type SessionMessageModelSelected = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  type: "model-switched"
  model: ModelRef
  previous?: ModelRef
}

export type SessionGenerateResponse = { data: { text: string; agent: string; model: ModelRef } }

export type ConfigSettingsSummary = {
  model?: ModelRef
  modelSource: "configured" | "default" | "unavailable"
  globalModel?: ModelRef
  globalDiffers: boolean
  tiers: Array<{
    tier: "fast" | "standard" | "strong"
    model?: ModelRef
    globalModel?: ModelRef
    globalDiffers: boolean
  }>
  agents: Array<{ id: string; model: ModelRef; globalModel?: ModelRef; globalDiffers: boolean }>
}

export type SessionNativeImportPreview = {
  source: SessionNativeImportSource
  sourceID: string
  title?: string
  directory?: string
  messages: number
  bytes: number
  created?: number
  updated?: number
  omitted: { tools: number; attachments: number }
  capabilities: SessionNativeImportCapabilities
  sessionID?: string
}

export type PromptFileAttachment = {
  data: PromptBase64
  mime: string
  source: PromptFileSource
  name?: string
  description?: string
  mention?: PromptMention
}

export type PromptAgentAttachment = { name: string; mention?: PromptMention }

export type PromptSkillAttachment = { id: string; name: string; text?: string; mention?: PromptMention }

export type SessionMessageAssistantText = { type: "text"; text: string; state?: SessionMessageProviderState }

export type SessionMessageAssistantReasoning = {
  type: "reasoning"
  text: string
  state?: SessionMessageProviderState
  time?: { created: number; completed?: number }
}

export type ToolContent = ToolTextContent | ToolFileContent

export type SessionMessageAssistantRetry = { attempt: number; at: number; error: SessionStructuredError }

export type SessionMessageCompactionFailed = {
  type: "compaction"
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  status: "failed"
  reason: "auto" | "manual"
  error: SessionStructuredError
  cost?: MoneyUSD
  tokens?: TokenUsageInfo
}

export type SessionProviderContext = { version: 1; provenance: SessionProviderContextProvenance; messages: JsonValue }

export type SessionInboxSynthetic = {
  id: string
  sessionID: string
  time: { created: number }
  type: "synthetic"
  payload: SessionInboxSyntheticPayload
  delivery: SessionInboxDelivery
}

export type SessionInboxCompaction = {
  id: string
  sessionID: string
  time: { created: number }
  type: "compaction"
  payload: SessionInboxCompactionPayload
  delivery: SessionInboxDelivery
}

export type SessionContextBreakdownInfo = {
  model: ModelRef
  limit: { context: number; input?: number }
  measured?: number
  total: number
  estimated: boolean
  categories: Array<{ category: SessionContextBreakdownCategory; tokens: number }>
  items: Array<{ category: SessionContextBreakdownCategory; label: string; source?: string; tokens: number }>
  omitted: Array<{ server: string; status: "pending" | "disabled" | "failed" | "needs_auth"; error?: string }>
  compaction?: { messageID: string; reason: "auto" | "manual"; time: number }
}

export type InstructionEntryInfo = { key: InstructionEntryKey; value: JsonValue }

export type InstructionEntrySnapshot = Array<{ key: InstructionEntryKey; value: JsonValue; removed: boolean }>

export type SessionAgentSelected = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.agent.selected"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; agent: string; previous?: string }
}

export type SessionModelSelected = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.model.selected"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; model: ModelRef; previous?: ModelRef }
}

export type SessionRenamed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.renamed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; title: string }
}

export type SessionResumeRequested = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.resume.requested"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; requesterID: string; taskID: string }
}

export type SessionViewed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.viewed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; idle: number }
}

export type SessionDeleted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.deleted"
  durable: { aggregateID: string; seq: number; version: 2 }
  location?: LocationRef
  data: { sessionID: string }
}

export type SessionInboxDelivered = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.inbox.delivered"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; inboxID: string }
}

export type SessionInboxCancelled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.inbox.cancelled"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; inboxID: string }
}

export type SessionInboxDeliveryChanged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.inbox.delivery.changed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; inboxID: string; delivery: SessionInboxDelivery }
}

export type SessionExecutionStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.execution.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string }
}

export type SessionExecutionSucceeded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.execution.succeeded"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string }
}

export type SessionExecutionFailed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.execution.failed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; error: SessionStructuredError }
}

export type SessionExecutionInterrupted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.execution.interrupted"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; reason: "user" | "shutdown" | "superseded" | "inactivity" }
}

export type SessionInstructionsUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.instructions.updated"
  durable: { aggregateID: string; seq: number; version: 2 }
  location?: LocationRef
  data: { sessionID: string; delta: { [x: string]: string | "removed" }; text?: string }
}

export type SessionSynthetic = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.synthetic"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; text: string; description?: string; metadata?: { [x: string]: any } }
}

export type SessionSkillActivated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.skill.activated"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; id: string; name: string; text: string }
}

export type SessionStepStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.step.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    agent: string
    model: ModelRef
    snapshot?: string
    started: number
  }
}

export type SessionStepStreamed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.step.streamed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string }
}

export type SessionTextStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.text.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; ordinal: number }
}

export type SessionToolInputStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.input.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; id: string; name: string }
}

export type SessionToolInputEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.input.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; id: string; text: string }
}

export type SessionRetryScheduled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.retry.scheduled"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    attempt: number
    at: number
    error: SessionStructuredError
    waitingUntil?: number
  }
}

export type SessionCompactionStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.compaction.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; reason: "auto" | "manual"; recent: string; inputID?: string }
}

export type SessionCompactionFailed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.compaction.failed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    reason: "auto" | "manual"
    error: SessionStructuredError
    inputID?: string
    cost?: MoneyUSD
    tokens?: TokenUsageInfo
  }
}

export type SessionRevertCleared = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.revert.cleared"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string }
}

export type SessionRevertCommitted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.revert.committed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; to: string }
}

export type SessionUsageRecorded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.usage.recorded"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; source: "title" | "compaction" | "suggestion"; cost: MoneyUSD; tokens: TokenUsageInfo }
}

export type LocationShutdown = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "location.shutdown"
  location?: LocationRef
  data: {}
}

export type ModelsDevRefreshed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "models-dev.refreshed"
  location?: LocationRef
  data: {}
}

export type CredentialUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "credential.updated"
  location?: LocationRef
  data: {}
}

export type CredentialSwitched = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "credential.switched"
  location?: LocationRef
  data: { integrationID: string; credentialID: string | null }
}

export type IntegrationUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "integration.updated"
  location?: LocationRef
  data: {}
}

export type ProviderUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "provider.updated"
  location?: LocationRef
  data: {}
}

export type ModelUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "model.updated"
  location?: LocationRef
  data: {}
}

export type AgentUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "agent.updated"
  location?: LocationRef
  data: {}
}

export type SessionPromptSuggestion = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.prompt.suggestion"
  location?: LocationRef
  data: { sessionID: string; suggestion?: string }
}

export type SessionUsageUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.usage.updated"
  location?: LocationRef
  data: { sessionID: string; cost: MoneyUSD; tokens: TokenUsageInfo }
}

export type SessionTextDelta = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.text.delta"
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; ordinal: number; delta: string }
}

export type SessionReasoningDelta = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.reasoning.delta"
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; ordinal: number; delta: string }
}

export type SessionToolInputDelta = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.input.delta"
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; id: string; delta: string }
}

export type SessionToolProgress = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.progress"
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; id: string; metadata: { [x: string]: JsonValue } }
}

export type SessionCompactionDelta = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.compaction.delta"
  location?: LocationRef
  data: { sessionID: string; text: string }
}

export type HarnessBound = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.bound"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; provider: HarnessProvider }
}

export type HarnessLaunchEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.launch.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; launchID: string; reason: "exited" | "interrupted" | "failed"; exitCode: number | null }
}

export type HarnessLaunchRecoveryRequired = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.launch.recovery-required"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; launchID: string; reason: string }
}

export type HarnessRunAdmitted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.run.admitted"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; runID: string; launchID: string; text: string }
}

export type HarnessRunDispatchIntended = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.run.dispatch-intended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; runID: string; launchID: string }
}

export type HarnessRunDispatchAcknowledged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.run.dispatch-acknowledged"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; runID: string; launchID: string }
}

export type HarnessRunDispatchIndeterminate = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.run.dispatch-indeterminate"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; runID: string; launchID: string; reason: string }
}

export type HarnessRunTerminalized = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.run.terminalized"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; runID: string; status: "succeeded" | "failed" | "interrupted" }
}

export type HarnessInteractionResolved = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.interaction.resolved"
  location?: LocationRef
  data: { sessionID: string; interactionID: string; outcome: "accepted" | "declined" }
}

export type HarnessInteractionCancelled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.interaction.cancelled"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; interactionID: string }
}

export type HarnessWorkSettled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.work.settled"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; workID: string; status: "settled" | "failed" }
}

export type FilesystemChanged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "filesystem.changed"
  location?: LocationRef
  data: { file: string; event: "add" | "change" | "unlink" }
}

export type FilesystemEdited = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "filesystem.edited"
  location?: LocationRef
  data: { file: string; sessionID: string }
}

export type ReferenceUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "reference.updated"
  location?: LocationRef
  data: {}
}

export type PluginUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "plugin.updated"
  location?: LocationRef
  data: {}
}

export type WorktreeUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "worktree.updated"
  location?: LocationRef
  data: { projectID: string }
}

export type WorktreeResolved = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "worktree.resolved"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { projectID: string; directory: string; previous: string; adopted?: Array<string> }
}

export type CommandUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "command.updated"
  location?: LocationRef
  data: {}
}

export type ConfigUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "config.updated"
  location?: LocationRef
  data: {}
}

export type SkillUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "skill.updated"
  location?: LocationRef
  data: {}
}

export type SettingsUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "settings.updated"
  location?: LocationRef
  data: { sessionID: string; revision: number; keys: Array<string>; cause: "patch" | "rollback" }
}

export type PtyExited = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "pty.exited"
  location?: LocationRef
  data: { id: string; exitCode: number }
}

export type PtyDeleted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "pty.deleted"
  location?: LocationRef
  data: { id: string }
}

export type PersistentPtyRemoved = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "persistent-pty.removed"
  location?: LocationRef
  data: { sessionID: string; ptyID: string }
}

export type ShellExited = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "shell.exited"
  location?: LocationRef
  data: { id: string; exit?: number; status: "running" | "exited" | "timeout" | "killed" }
}

export type ShellDeleted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "shell.deleted"
  location?: LocationRef
  data: { id: string }
}

export type FormCancelled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "form.cancelled"
  location?: LocationRef
  data: { id: string; sessionID: string }
}

export type WebsearchUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "websearch.updated"
  location?: LocationRef
  data: {}
}

export type MailboxRead = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "mailbox.read"
  location?: LocationRef
  data: { id: string; to: string; read: number }
}

export type ChannelDeleted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "channel.deleted"
  location?: LocationRef
  data: { channelID: string }
}

export type ChannelRead = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "channel.read"
  location?: LocationRef
  data: { channelID: string; sessionID: string; cursor: number }
}

export type SessionIdle = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.idle"
  location?: LocationRef
  data: { sessionID: string }
}

export type InstallationUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "installation.updated"
  location?: LocationRef
  data: { version: string }
}

export type InstallationUpdateAvailable = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "installation.update-available"
  location?: LocationRef
  data: { version: string }
}

export type VcsBranchUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "vcs.branch.updated"
  location?: LocationRef
  data: { branch?: string }
}

export type McpStatusChanged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "mcp.status.changed"
  location?: LocationRef
  data: { server: string }
}

export type McpResourcesChanged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "mcp.resources.changed"
  location?: LocationRef
  data: { server: string }
}

export type SessionMoved = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.moved"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; location: LocationRef; projectID: string; subpath?: string }
}

export type SessionInboxMovePayload1 = { location: LocationRef; projectID: string; subpath?: string }

export type SessionMetadataUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.metadata.updated"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; metadata: SessionMetadata }
}

export type SessionContextReceipted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.context.receipted"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; providers: Array<SessionEventContextReceipt> }
}

export type SessionShellStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.shell.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; shell: ShellInfo }
}

export type SessionShellEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.shell.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    shell: ShellInfo
    output: { output: string; cursor: number; size: number; truncated: boolean }
  }
}

export type ShellCreated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "shell.created"
  location?: LocationRef
  data: { info: ShellInfo }
}

export type SessionStepEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.step.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    finish: "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"
    rawFinish?: string
    providerState?: SessionMessageProviderState1
    cost: MoneyUSD
    tokens: TokenUsageInfo
    snapshot?: string
    files?: Array<string>
    snapshotFailed?: boolean
  }
}

export type SessionStepFailed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.step.failed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    error: SessionStructuredError
    finish?: "content-filter"
    rawFinish?: string
    providerState?: SessionMessageProviderState1
    cost?: MoneyUSD
    tokens?: TokenUsageInfo
    snapshot?: string
    files?: Array<string>
    snapshotFailed?: boolean
  }
}

export type SessionTextEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.text.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    ordinal: number
    text: string
    state?: SessionMessageProviderState1
  }
}

export type SessionReasoningStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.reasoning.started"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; assistantMessageID: string; ordinal: number; state?: SessionMessageProviderState1 }
}

export type SessionReasoningEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.reasoning.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    ordinal: number
    text: string
    state?: SessionMessageProviderState1
  }
}

export type SessionToolCalled = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.called"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    id: string
    input: { [x: string]: any }
    executed: boolean
    state?: SessionMessageProviderState1
  }
}

export type SessionMessageAssistantText1 = { type: "text"; text: string; state?: SessionMessageProviderState1 }

export type SessionMessageAssistantReasoning1 = {
  type: "reasoning"
  text: string
  state?: SessionMessageProviderState1
  time?: { created: number; completed?: number }
}

export type ToolContent1 = ToolTextContent | ToolFileContent1

export type FormNumberField = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen>
  type: "number"
  minimum?: number | "Infinity" | "-Infinity" | "NaN"
  maximum?: number | "Infinity" | "-Infinity" | "NaN"
  default?: number | "Infinity" | "-Infinity" | "NaN"
}

export type FormIntegerField = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen>
  type: "integer"
  minimum?: number | "Infinity" | "-Infinity" | "NaN"
  maximum?: number | "Infinity" | "-Infinity" | "NaN"
  default?: number | "Infinity" | "-Infinity" | "NaN"
}

export type FormBooleanField = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen>
  type: "boolean"
  default?: boolean
}

export type FormStringField = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen>
  type: "string"
  format?: "email" | "uri" | "date" | "date-time"
  minLength?: number
  maxLength?: number
  pattern?: string
  placeholder?: string
  default?: string
  options?: Array<FormOption>
  custom?: boolean
}

export type FormMultiselectField = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen>
  type: "multiselect"
  options: Array<FormOption>
  minItems?: number
  maxItems?: number
  custom?: boolean
  default?: Array<string>
}

export type FormAnswer = { [x: string]: FormValue }

export type HarnessReadinessEvidence = {
  version: HarnessProviderVersion
  authentication: HarnessAuthenticationEvidence
  capabilities: Array<HarnessProtocolCapability>
}

export type HarnessLaunchEvidence = {
  configuration: HarnessLaunchConfiguration
  protocol: HarnessProtocol
  version: HarnessProviderVersion
  authentication: HarnessAuthenticationEvidence
  capabilities: Array<HarnessProtocolCapability>
}

export type HarnessPublicConfig = {
  enabled?: boolean | undefined
  default?: HarnessProvider | undefined
  providers?:
    | { codex?: HarnessPublicProviderConfig | undefined; claude?: HarnessPublicProviderConfig | undefined }
    | undefined
}

export type HarnessInteractionResponse = { data: HarnessInteractionState }

export type HarnessTranscriptAppended = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.transcript.appended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; transcript: HarnessTranscript }
}

export type HarnessInteractionRequested = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.interaction.requested"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; interaction: HarnessInteraction }
}

export type HarnessWorkObserved = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.work.observed"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; work: HarnessWork }
}

export type HarnessRunResponse = { data: HarnessRun }

export type ModelCompatibility = {
  reasoningField?: ModelReasoningField
  requireReasoning?: boolean
  maxTokensField?: ModelMaxTokensField
  requireFinishReason?: boolean
  requireAssistantAfterTool?: boolean
  supportsPromptCacheKey?: boolean
}

export type ModelCost = {
  tier?: { type: "context"; size: number }
  input: MoneyUSDPerMillionTokens
  output: MoneyUSDPerMillionTokens
  cache: { read: MoneyUSDPerMillionTokens; write: MoneyUSDPerMillionTokens }
}

export type ThemeList = { themes: Array<ThemeEntry>; invalid: Array<ThemeInvalid> }

export type MermaidDiagram = { kind: string; lines: Array<Array<MermaidRun>> }

export type ExtensionListResponse = { data: Array<ExtensionEntry> }

export type ExtensionResponse = { data: ExtensionEntry }

export type ExtensionGrantResponse = { data: ExtensionEntry }

export type ExtensionRevokeResponse = { data: ExtensionEntry }

export type ProviderProbeResult = {
  ok: boolean
  status?: number | "Infinity" | "-Infinity" | "NaN"
  ms: number | "Infinity" | "-Infinity" | "NaN"
  models: Array<ProviderProbeModel>
  error?: string
}

export type ConnectionInfo = ConnectionCredentialInfo | ConnectionEnvInfo

export type McpServer = {
  name: string
  status: McpStatusConnected | McpStatusPending | McpStatusDisabled | McpStatusFailed | McpStatusNeedsAuth
  integrationID?: string
  scope?: "global" | "project"
}

export type McpResourceCatalog = { resources: Array<McpResource>; templates: Array<McpResourceTemplate> }

export type AclpProvider = {
  id: string
  enabled: boolean
  required: boolean
  command: Array<string>
  env_keys: Array<string>
  max_tokens: number
  max_items: number
  timeout_ms: number
  events: Array<string>
  input_fields: Array<string>
  profiles?: Array<string>
  state: AclpState
  items?: number
  error?: string
}

export type Project = {
  id: string
  canonical: string
  vcs?: ProjectVcs
  name?: string
  icon?: ProjectIcon
  commands?: ProjectCommands
  time: ProjectTime
  sandboxes: Array<string>
}

export type ProjectUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "project.updated"
  location?: LocationRef
  data: {
    id: string
    canonical: string
    vcs?: ProjectVcs
    name?: string
    icon?: ProjectIcon
    commands?: ProjectCommands
    time: ProjectTime
    sandboxes: Array<string>
  }
}

export type PermissionRequest = {
  id: string
  sessionID: string
  action: string
  resources: Array<string>
  save?: Array<string>
  metadata?: { [x: string]: JsonValue }
  source?: PermissionSource
  message?: string
}

export type PermissionAsked = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "permission.asked"
  location?: LocationRef
  data: {
    id: string
    sessionID: string
    action: string
    resources: Array<string>
    save?: Array<string>
    metadata?: { [x: string]: any }
    source?: PermissionSource
    message?: string
  }
}

export type LspResult = {
  backend: "lsp" | "text"
  semantic: boolean
  server?: string
  revision: string
  reason?: string
  items: Array<LspItem>
}

export type WikiIndex = { root: string; pages: Array<WikiPage> }

export type SkillListEntry = {
  id: string
  name: string
  description?: string
  autoinvoke?: boolean
  scope?: "bundled" | "user" | "project"
  path: string
  content: string
  usage: SkillUsage
}

export type SessionWatchStarted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.watch.started"
  location?: LocationRef
  data: { sessionID: string; watch: WatchInfo }
}

export type SessionWatchUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.watch.updated"
  location?: LocationRef
  data: { sessionID: string; watch: WatchInfo }
}

export type PresentationCard = {
  kind: "execution"
  title: string
  status: "pending" | "completed" | "failed"
  fallback: string
  files: Array<PresentationFile>
}

export type CodeViewOp =
  | { action: "open"; anchor: CodeViewAnchor; placement?: CodeViewPlacement; focus?: boolean }
  | { action: "close"; path: string }
  | { action: "restore" }

export type CodeviewAcked = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "codeview.acked"
  location?: LocationRef
  data: { commandID: string; outcome: CodeViewOutcome; reason?: string }
}

export type PermissionReplied = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "permission.replied"
  location?: LocationRef
  data: { sessionID: string; requestID: string; reply: PermissionReply }
}

export type PtyCreated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "pty.created"
  location?: LocationRef
  data: { info: Pty }
}

export type PtyUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "pty.updated"
  location?: LocationRef
  data: { info: Pty }
}

export type PersistentPtyAdded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "persistent-pty.added"
  location?: LocationRef
  data: { sessionID: string; terminal: PersistentPtyInfo }
}

export type PersistentPtySnapshot = {
  info: PersistentPtyInfo
  text: string
  checkpoint: string
  cursor: { x: number; y: number }
}

export type FormStringField1 = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen1>
  type: "string"
  format?: "email" | "uri" | "date" | "date-time"
  minLength?: number
  maxLength?: number
  pattern?: string
  placeholder?: string
  default?: string
  options?: Array<FormOption>
  custom?: boolean
}

export type FormNumberField1 = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen1>
  type: "number"
  minimum?: number
  maximum?: number
  default?: number
}

export type FormIntegerField1 = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen1>
  type: "integer"
  minimum?: number
  maximum?: number
  default?: number
}

export type FormBooleanField1 = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen1>
  type: "boolean"
  default?: boolean
}

export type FormMultiselectField1 = {
  key: string
  title?: string
  description?: string
  required?: boolean
  hidden?: boolean
  when?: Array<FormWhen1>
  type: "multiselect"
  options: Array<FormOption>
  minItems?: number
  maxItems?: number
  custom?: boolean
  default?: Array<string>
}

export type FormAnswer1 = { [x: string]: FormValue1 }

export type MailboxSent = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "mailbox.sent"
  location?: LocationRef
  data: { message: MailboxInfo }
}

export type ChannelCreated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "channel.created"
  location?: LocationRef
  data: { channel: ChannelInfo }
}

export type ChannelUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "channel.updated"
  location?: LocationRef
  data: { channel: ChannelInfo }
}

export type ChannelSummary = {
  channel: ChannelInfo
  member: boolean
  notify: "all" | "mentions" | "none"
  unread: number
  mentions: number
}

export type ChannelPosted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "channel.posted"
  location?: LocationRef
  data: { channel: ChannelInfo; post: ChannelPost }
}

export type WorkflowRun = {
  id: string
  sessionID: string
  workflow: string
  source: "builtin" | "project" | "global" | "dynamic"
  path?: string
  input?: string
  description?: string
  args?: any
  status: "queued" | "running" | "waiting" | "paused" | "failed" | "completed" | "cancelled"
  currentStep?: string
  reason?: string
  result?: any
  error?: string
  waitingUntil?: number
  projection?: WorkflowProjection
  time: { created: number; updated: number; completed?: number }
}

export type WorkflowRun1 = {
  id: string
  sessionID: string
  workflow: string
  source: "builtin" | "project" | "global" | "dynamic"
  path?: string
  input?: string
  description?: string
  args: JsonValue
  status: "queued" | "running" | "waiting" | "paused" | "failed" | "completed" | "cancelled"
  currentStep?: string
  reason?: string
  result: JsonValue
  error?: string
  waitingUntil?: number
  projection?: WorkflowProjection
  time: { created: number; updated: number; completed?: number }
}

export type WorkflowStepUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "workflow.step.updated"
  location?: LocationRef
  data: { step: WorkflowStep }
}

export type TeamInfo = {
  id: string
  name: string
  leadSessionID: string
  members: Array<TeamMember>
  time: { created: number; updated: number }
}

export type SessionStatusUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.status"
  location?: LocationRef
  data: { sessionID: string; status: SessionStatus }
}

export type ReferenceSource = ReferenceLocalSource | ReferenceGitSource

export type WorktreeList = Array<WorktreeDirectory>

export type RepoSetInfo = { id: string; name: string; members: Array<RepoSetMember>; timeCreated: number }

export type RepoSetTask = {
  id: string
  setID: string
  name: string
  members: Array<RepoSetTaskMember>
  timeCreated: number
}

export type VcsInfo = { provider?: string; branch: VcsBranch }

export type ConfigHooks = {
  WorkflowStart?: Array<ConfigHooksHandler>
  WorkflowStop?: Array<ConfigHooksHandler>
  TaskCreated?: Array<ConfigHooksHandler>
  TaskStarted?: Array<ConfigHooksHandler>
  TaskCompleted?: Array<ConfigHooksHandler>
  TaskFailed?: Array<ConfigHooksHandler>
  BeforeTool?: Array<ConfigHooksHandler>
  AfterTool?: Array<ConfigHooksHandler>
  ToolFailed?: Array<ConfigHooksHandler>
  BeforeModel?: Array<ConfigHooksHandler>
  AfterModel?: Array<ConfigHooksHandler>
  BeforeCompact?: Array<ConfigHooksHandler>
  AfterCompact?: Array<ConfigHooksHandler>
  AgentIdle?: Array<ConfigHooksHandler>
}

export type ConfigCompat = { claude?: ConfigCompatClaude }

export type HarnessPublicConfig1 = {
  enabled?: boolean | null
  default?: HarnessProvider | null
  providers?: { codex?: HarnessPublicProviderConfig1 | null; claude?: HarnessPublicProviderConfig1 | null } | null
}

export type BrowserStatus = {
  available: boolean
  connected: boolean
  paired: boolean
  stale: boolean
  extension?: BrowserExtension
  error?: string
}

export type WorkflowDefinition = {
  name: string
  description?: string
  phases?: Array<WorkflowPhase>
  source: "builtin" | "project" | "global" | "dynamic"
  path?: string
}

export type WorkflowDesignGate = {
  kind: "review" | "test" | "approval"
  commands?: Array<string>
  repair?: WorkflowDesignRepair
}

export type SessionInboxMove = {
  id: string
  sessionID: string
  time: { created: number }
  type: "move"
  delivery: SessionInboxDelivery
  payload: SessionInboxMovePayload
}

export type ModelVariant = {
  id: string
  settings?: ModelSettings
  headers?: { [x: string]: string }
  body?: { [x: string]: any }
}

export type ProviderRequest = {
  settings: ProviderSettings
  headers: { [x: string]: string }
  body: { [x: string]: any }
}

export type ProviderInfo = {
  id: string
  canonical?: string
  integrationID?: string
  name: string
  activation: "auto" | "enabled" | "disabled"
  package: string
  settings?: ProviderSettings
  headers?: { [x: string]: string }
  body?: { [x: string]: any }
}

export type PermissionRuleset = Array<PermissionRule>

export type HarnessConversationIdentified = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.conversation.identified"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; conversation: HarnessConversation }
}

export type TaskInfo = {
  id: string
  title: string
  description?: string
  parentID: string
  sessionID?: string
  owner?: string
  status: "pending" | "blocked" | "ready" | "running" | "waiting" | "completed" | "failed" | "cancelled" | "timed_out"
  dependencies: Array<string>
  agent?: string
  model?: string
  background: boolean
  isolation?: "worktree"
  worktree?: TaskWorktree
  workflow?: TaskWorkflowRef
  teamID?: string
  usage?: TaskUsage
  attempt?: number
  stalled?: boolean
  stallRestarted?: boolean
  waitingUntil?: number
  result?: string
  error?: string
  time: { created: number; updated: number; started?: number; completed?: number }
}

export type SessionRevertStaged = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.revert.staged"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; revert: SessionRevert }
}

export type SessionStatsInfo = {
  range: { from: number; to: number }
  sessions: number
  subagents: number
  prompts: number
  steps: number
  tokens: TokenUsageInfo
  cost: MoneyUSD
  tools: SessionStatsTools
  activeDays: number
  streak: number
  activity: Array<SessionStatsActivity>
  models: Array<SessionStatsModelUsage>
}

export type SessionMessageUser = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  text: string
  files?: Array<PromptFileAttachment>
  agents?: Array<PromptAgentAttachment>
  skills?: Array<PromptSkillAttachment>
  type: "user"
}

export type SessionInboxUserPayload = {
  text: string
  files?: Array<PromptFileAttachment>
  agents?: Array<PromptAgentAttachment>
  skills?: Array<PromptSkillAttachment>
  metadata?: { [x: string]: JsonValue }
}

export type SessionInboxUserPayload1 = {
  text: string
  files?: Array<PromptFileAttachment>
  agents?: Array<PromptAgentAttachment>
  skills?: Array<PromptSkillAttachment>
  metadata?: { [x: string]: any }
}

export type SessionMessageToolStateCompleted = {
  status: "completed"
  input: { [x: string]: JsonValue }
  content: [ToolContent, ...Array<ToolContent>]
  metadata?: { [x: string]: JsonValue }
}

export type SessionMessageToolStateError = {
  status: "error"
  input: { [x: string]: JsonValue }
  error: SessionStructuredError
  content?: [ToolContent, ...Array<ToolContent>]
  metadata?: { [x: string]: JsonValue }
}

export type SessionMessageCompactionCompleted = {
  type: "compaction"
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number }
  status: "completed"
  reason: "auto" | "manual"
  model?: ModelRef
  providerState?: SessionMessageProviderState
  summary: string
  recent: string
  providerContext?: SessionProviderContext
  cost?: MoneyUSD
  tokens?: TokenUsageInfo
}

export type SessionCompactionEnded = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.compaction.ended"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    reason: "auto" | "manual"
    model?: ModelRef
    providerState?: SessionMessageProviderState1
    providerContext?: SessionProviderContext
    text: string
    recent: string
    cost?: MoneyUSD
    tokens?: TokenUsageInfo
  }
}

export type SessionForked = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.forked"
  durable: { aggregateID: string; seq: number; version: 3 }
  location?: LocationRef
  data: {
    sessionID: string
    parentID: string
    boundary: SessionForkBoundary
    appended?: { question: string; answer: string; agent: string; model: ModelRef }
    agent?: string
    model?: ModelRef
    instructions?: { [x: string]: string }
    instructionEntries?: InstructionEntrySnapshot
  }
}

export type SessionToolSuccess = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.success"
  durable: { aggregateID: string; seq: number; version: 2 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    id: string
    content: [ToolContent1, ...Array<ToolContent1>]
    metadata?: { [x: string]: JsonValue }
    executed: boolean
    resultState?: SessionMessageProviderState1
  }
}

export type SessionToolFailed = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.tool.failed"
  durable: { aggregateID: string; seq: number; version: 2 }
  location?: LocationRef
  data: {
    sessionID: string
    assistantMessageID: string
    id: string
    error: SessionStructuredError
    content?: [ToolContent1, ...Array<ToolContent1>]
    metadata?: { [x: string]: JsonValue }
    executed: boolean
    resultState?: SessionMessageProviderState1
  }
}

export type SessionMessageToolStateCompleted1 = {
  status: "completed"
  input: { [x: string]: any }
  content: [ToolContent1, ...Array<ToolContent1>]
  metadata?: { [x: string]: JsonValue }
}

export type SessionMessageToolStateError1 = {
  status: "error"
  input: { [x: string]: any }
  error: SessionStructuredError
  content?: [ToolContent1, ...Array<ToolContent1>]
  metadata?: { [x: string]: JsonValue }
}

export type FormField =
  | FormStringField
  | FormNumberField
  | FormIntegerField
  | FormBooleanField
  | FormMultiselectField
  | FormExternalField

export type FormState = { status: "pending" } | { status: "answered"; answer: FormAnswer } | { status: "cancelled" }

export type HarnessReadyReadiness = { state: "ready"; protocol: HarnessProtocol; evidence?: HarnessReadinessEvidence }

export type HarnessLaunch = {
  id: string
  provider: HarnessProvider
  status: "active" | "ended" | "recovery-required"
  reason?: string
  exitCode?: number
  evidence?: HarnessLaunchEvidence
}

export type HarnessReplayFact =
  | { type: "harness.bound"; data: { sessionID: string; provider: HarnessProvider } }
  | { type: "harness.conversation.identified"; data: { sessionID: string; conversation: HarnessConversation } }
  | {
      type: "harness.launch.admitted"
      data: { sessionID: string; launchID: string; provider: HarnessProvider; evidence?: HarnessLaunchEvidence }
    }
  | {
      type: "harness.launch.ended"
      data: {
        sessionID: string
        launchID: string
        reason: "exited" | "interrupted" | "failed"
        exitCode: number | null
      }
    }
  | { type: "harness.launch.recovery-required"; data: { sessionID: string; launchID: string; reason: string } }
  | { type: "harness.run.admitted"; data: { sessionID: string; runID: string; launchID: string; text: string } }
  | { type: "harness.run.dispatch-intended"; data: { sessionID: string; runID: string; launchID: string } }
  | { type: "harness.run.dispatch-acknowledged"; data: { sessionID: string; runID: string; launchID: string } }
  | {
      type: "harness.run.dispatch-indeterminate"
      data: { sessionID: string; runID: string; launchID: string; reason: string }
    }
  | {
      type: "harness.run.terminalized"
      data: { sessionID: string; runID: string; status: "succeeded" | "failed" | "interrupted" }
    }
  | { type: "harness.transcript.appended"; data: { sessionID: string; transcript: HarnessTranscript } }
  | { type: "harness.interaction.requested"; data: { sessionID: string; interaction: HarnessInteraction } }
  | {
      type: "harness.interaction.settled"
      data: { sessionID: string; interactionID: string; outcome?: "accepted" | "declined" }
    }
  | { type: "harness.interaction.cancelled"; data: { sessionID: string; interactionID: string } }
  | { type: "harness.work.observed"; data: { sessionID: string; work: HarnessWork } }
  | { type: "harness.work.settled"; data: { sessionID: string; workID: string; status: "settled" | "failed" } }

export type HarnessLaunchAdmitted = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "harness.launch.admitted"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; launchID: string; provider: HarnessProvider; evidence?: HarnessLaunchEvidence }
}

export type HarnessConfigResponse = { data: HarnessPublicConfig }

export type ThemeListResponse = { data: ThemeList }

export type MermaidRenderResponse = { data: MermaidDiagram | null }

export type PresentationDescriptor = {
  id: string
  version: 1
  sessionID: string
  revision: number
  card: PresentationCard
  actions: Array<PresentationAction>
  source: { kind: "session"; updated: number }
}

export type CodeviewCommand = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "codeview.command"
  location?: LocationRef
  data: { commandID: string; sessionID: string; ops: Array<CodeViewOp>; reason?: string }
}

export type FormField1 =
  | FormStringField1
  | FormNumberField1
  | FormIntegerField1
  | FormBooleanField1
  | FormMultiselectField1
  | FormExternalField

export type FormReplied = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "form.replied"
  location?: LocationRef
  data: { id: string; sessionID: string; answer: FormAnswer1 }
}

export type WorkflowRunUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "workflow.run.updated"
  location?: LocationRef
  data: { run: WorkflowRun }
}

export type WorkflowDetail = { run: WorkflowRun1; steps: Array<WorkflowStep1> }

export type TeamUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "team.updated"
  location?: LocationRef
  data: { team: TeamInfo }
}

export type ReferenceInfo = {
  name: string
  path: string
  description?: string
  hidden?: boolean
  source: ReferenceSource
}

export type WorkflowDesignTask = {
  id: string
  title: string
  prompt: string
  role: string
  dependsOn: Array<string>
  gate?: WorkflowDesignGate
}

export type ModelInfo = {
  id: string
  modelID: string
  providerID: string
  canonical?: string
  family?: string
  name: string
  compatibility?: ModelCompatibility
  package?: string
  settings?: ModelSettings
  headers?: { [x: string]: string }
  body?: { [x: string]: any }
  capabilities: ModelCapabilities
  variants: Array<ModelVariant>
  time: { released: number }
  cost: Array<ModelCost>
  status: "alpha" | "beta" | "deprecated" | "active"
  enabled: boolean
  limit: { context: number; input?: number; output: number }
}

export type AgentInfo = {
  id: string
  name: string
  model?: ModelRef
  request: ProviderRequest
  system?: string
  description?: string
  mode: "subagent" | "primary" | "all"
  hidden: boolean
  color?: AgentColor
  steps?: number
  timeout?: number
  permissions: PermissionRuleset
  provenance?: AgentProvenance
}

export type SessionPermissions = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.permissions"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; permissions: PermissionRuleset }
}

export type SessionInfo = {
  id: string
  executionKind?: HarnessExecutionKind
  harness?: HarnessBinding
  parentID?: string
  fork?: { sessionID: string; boundary: SessionForkBoundary }
  projectID: string
  agent?: string
  model?: ModelRef
  cost: MoneyUSD
  tokens: TokenUsageInfo
  outcome?: "succeeded" | "failed" | "interrupted"
  time: { created: number; updated: number; idle?: number; viewed?: number; archived?: number }
  title?: string
  subpath?: string
  metadata?: SessionMetadata
  resume?: SessionResume
  permissions?: PermissionRuleset
  revert?: SessionRevert
  location: LocationPublicRef
}

export type SessionCreated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.created"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: {
    sessionID: string
    projectID: string
    location: LocationRef
    subpath?: string
    parentID?: string
    slug: string
    title?: string
    agent?: string
    model?: ModelRef
    metadata?: SessionMetadata
    permissions?: PermissionRuleset
    executionKind?: HarnessExecutionKind
    harness?: HarnessBinding
    version: string
  }
}

export type ConfigPublicInfo = {
  $schema?: string
  shell?: string
  model?: string | { providerID: string; model: string; variant?: string }
  model_tiers?: {
    fast?: string | { providerID: string; model: string; variant?: string }
    standard?: string | { providerID: string; model: string; variant?: string }
    strong?: string | { providerID: string; model: string; variant?: string }
  }
  default_agent?: string
  update?: "disable" | "notify" | "auto"
  share?: "manual" | "auto" | "disabled"
  enterprise?: { url?: string }
  username?: string
  permissions?: PermissionRuleset
  agents?: {
    [x: string]: {
      model?: string | { providerID: string; model: string; variant?: string }
      request?: { headers?: { [x: string]: string }; body?: { [x: string]: JsonValue } }
      system?: string
      description?: string
      mode?: "subagent" | "primary" | "all"
      hidden?: boolean
      color?: string
      steps?: number
      timeout?: number
      disabled?: boolean
      permissions?: PermissionRuleset
      provenance?: AgentProvenance
    }
  }
  snapshots?: boolean
  prompt_suggestion?: boolean
  watcher?: { ignore?: Array<string> }
  formatter?:
    | boolean
    | {
        [x: string]: {
          disabled?: boolean
          command?: Array<string>
          environment?: { [x: string]: string }
          extensions?: Array<string>
        }
      }
  lsp?:
    | boolean
    | {
        [x: string]:
          | { disabled: true }
          | {
              command: Array<string>
              extensions?: Array<string>
              disabled?: boolean
              env?: { [x: string]: string }
              initialization?: { [x: string]: JsonValue }
            }
      }
  media?: { image?: { auto_resize?: boolean; max_width?: number; max_height?: number; max_base64_bytes?: number } }
  tool_output?: { max_lines?: number; max_bytes?: number }
  database?: ConfigDatabase
  mcp?: {
    timeout?: { startup?: number; catalog?: number; execution?: number }
    servers?: {
      [x: string]:
        | {
            type: "local"
            command: Array<string>
            cwd?: string
            environment?: { [x: string]: string }
            disabled?: boolean
            codemode?: boolean
            timeout?: { startup?: number; catalog?: number; execution?: number }
            protocol?: McpProtocol
          }
        | {
            type: "remote"
            url: string
            headers?: { [x: string]: string }
            oauth?:
              | {
                  client_id?: string
                  client_secret?: string
                  scope?: string
                  callback_port?: number
                  redirect_uri?: string
                  auth_server_metadata_url?: string
                }
              | false
            disabled?: boolean
            codemode?: boolean
            timeout?: { startup?: number; catalog?: number; execution?: number }
            protocol?: McpProtocol
          }
    }
  }
  aclp?: {
    providers?: {
      [x: string]: {
        command: Array<string>
        env?: { [x: string]: string }
        input_fields?: Array<
          | "current_task"
          | "message_text"
          | "tool_name"
          | "tool_arguments"
          | "tool_result"
          | "tool_call_ids"
          | "compaction_summary"
        >
        events?: Array<
          | "session.started"
          | "message.received"
          | "tool.started"
          | "tool.completed"
          | "context.compacted"
          | "session.ended"
        >
        max_tokens?: number
        max_items?: number
        timeout_ms?: number
        required?: boolean
        enabled?: boolean
      }
    }
  }
  compaction?: { auto?: boolean; keep?: { tokens?: number }; buffer?: number }
  skills?: Array<string>
  commands?: {
    [x: string]: {
      template: string
      description?: string
      agent?: string
      model?: string | { providerID: string; model: string; variant?: string }
      subagent?: boolean
      subtask?: boolean
    }
  }
  instructions?: Array<string>
  references?: {
    [x: string]:
      | string
      | { repository: string; branch?: string; description?: string; hidden?: boolean }
      | { path: string; description?: string; hidden?: boolean }
  }
  websearch?: false | { provider: "random" | (string & {}) }
  plugins?: Array<string | { package: string; options?: { [x: string]: JsonValue } }>
  worktree?: ConfigWorktree
  warming?: boolean | { prompt?: string; interval?: string; duration?: string }
  hooks?: ConfigHooks
  compat?: ConfigCompat
  goal?: ConfigGoal
  workflow?: ConfigWorkflow
  providers?: {
    [x: string]: {
      canonical?: string
      name?: string
      env?: Array<string>
      package?: string
      settings?: ConfigProviderSettings
      headers?: { [x: string]: string }
      body?: { [x: string]: JsonValue }
      models?: {
        [x: string]: {
          modelID?: string
          family?: string
          name?: string
          compatibility?: ModelCompatibility
          package?: string
          settings?: ConfigModelSettings
          headers?: { [x: string]: string }
          body?: { [x: string]: JsonValue }
          capabilities?: { tools?: boolean; input?: Array<string>; output?: Array<string> }
          variants?: Array<{
            id: string
            settings?: ConfigModelSettings
            headers?: { [x: string]: string }
            body?: { [x: string]: JsonValue }
          }>
          cost?:
            | {
                tier?: { type: "context"; size: number }
                input: MoneyUSDPerMillionTokens
                output: MoneyUSDPerMillionTokens
                cache?: { read?: MoneyUSDPerMillionTokens; write?: MoneyUSDPerMillionTokens }
              }
            | Array<{
                tier?: { type: "context"; size: number }
                input: MoneyUSDPerMillionTokens
                output: MoneyUSDPerMillionTokens
                cache?: { read?: MoneyUSDPerMillionTokens; write?: MoneyUSDPerMillionTokens }
              }>
          disabled?: boolean
          limit?: { context?: number; input?: number; output?: number }
        }
      }
    }
  }
  experimental?: {
    portable_shell_scanner?: boolean
    subagent_depth?: number
    subagent_timeout?: number
    policies?: Array<{ action: "provider.use" | "permission"; resource: string; effect: "allow" | "deny" }>
  }
  harness?: HarnessPublicConfig1 | null
}

export type TaskUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "task.updated"
  location?: LocationRef
  data: { task: TaskInfo }
}

export type SessionInboxUser = {
  id: string
  sessionID: string
  time: { created: number }
  type: "user"
  payload: SessionInboxUserPayload
  delivery: SessionInboxDelivery
}

export type SessionInboxItem =
  | { type: "user"; payload: SessionInboxUserPayload1; delivery: SessionInboxDelivery }
  | { type: "synthetic"; payload: SessionInboxSyntheticPayload1; delivery: SessionInboxDelivery }
  | { type: "compaction"; payload: SessionInboxCompactionPayload; delivery: SessionInboxDelivery }
  | { type: "move"; payload: SessionInboxMovePayload1; delivery: SessionInboxDelivery }

export type SessionMessageAssistantTool = {
  type: "tool"
  id: string
  name: string
  executed?: boolean
  providerState?: SessionMessageProviderState
  providerResultState?: SessionMessageProviderState
  state:
    | SessionMessageToolStateStreaming
    | SessionMessageToolStateRunning
    | SessionMessageToolStateCompleted
    | SessionMessageToolStateError
  time: { created: number; ran?: number; completed?: number }
}

export type SessionMessageCompaction =
  | SessionMessageCompactionRunning
  | SessionMessageCompactionCompleted
  | SessionMessageCompactionFailed

export type SessionMessageAssistantTool1 = {
  type: "tool"
  id: string
  name: string
  executed?: boolean
  providerState?: SessionMessageProviderState1
  providerResultState?: SessionMessageProviderState1
  state:
    | SessionMessageToolStateStreaming
    | SessionMessageToolStateRunning1
    | SessionMessageToolStateCompleted1
    | SessionMessageToolStateError1
  time: { created: number; ran?: number; completed?: number }
}

export type FormFields = [FormField, ...Array<FormField>]

export type HarnessReadiness =
  | HarnessReadyReadiness
  | { state: "unavailable"; reason?: string }
  | { state: "missing" }
  | { state: "unusable" }
  | { state: "incompatible" }
  | { state: "authentication-required"; detail?: string }
  | { state: "configuration-required"; detail?: string }

export type HarnessSnapshot = {
  sessionID: string
  provider: HarnessProvider
  lifecycle: HarnessLifecycle
  freshness: HarnessFreshness
  cursor?: HarnessReplayCursor
  recoveryReason?: string
  conversation?: HarnessConversation
  launch?: HarnessLaunch
  run?: HarnessRun
  interactions: Array<HarnessInteractionState>
  work: Array<HarnessWorkState>
  transcript: Array<HarnessTranscript>
}

export type HarnessLogEntry = { seq: number; eventID: string; event: HarnessReplayFact; created: number }

export type FormFields2 = [FormField1, ...Array<FormField1>]

export type WorkflowDesign = {
  name: string
  description?: string
  revision: number
  roles: Array<WorkflowDesignRole>
  tasks: Array<WorkflowDesignTask>
  source?: "builtin" | "project" | "global" | "dynamic"
}

export type SessionsResponse = { data: Array<SessionInfo>; cursor: { previous?: string | null; next?: string | null } }

export type ConfigPublicDocument = { type: "document"; path?: string; info: ConfigPublicInfo }

export type SessionInboxInfo = SessionInboxUser | SessionInboxSynthetic | SessionInboxCompaction | SessionInboxMove

export type SessionInboxEnqueued = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.inbox.enqueued"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; inboxID: string; item: SessionInboxItem }
}

export type SessionMessageAssistant = {
  id: string
  metadata?: { [x: string]: JsonValue }
  time: { created: number; streamed?: number; completed?: number }
  type: "assistant"
  agent: string
  model: ModelRef
  content: Array<SessionMessageAssistantText | SessionMessageAssistantReasoning | SessionMessageAssistantTool>
  snapshot?: { start?: string; end?: string; files?: Array<string>; failed?: boolean }
  finish?: "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"
  rawFinish?: string
  providerState?: SessionMessageProviderState
  cost?: MoneyUSD
  tokens?: TokenUsageInfo
  error?: SessionStructuredError
  retry?: SessionMessageAssistantRetry
}

export type SessionMessageAssistantContentEncoded =
  | SessionMessageAssistantText1
  | SessionMessageAssistantReasoning1
  | SessionMessageAssistantTool1

export type FormInfo = { id: string; sessionID: string; title: string; metadata?: FormMetadata; fields: FormFields }

export type FormDetail = {
  id: string
  sessionID: string
  title: string
  metadata?: FormMetadata
  fields: FormFields
  state: FormState
}

export type IntegrationOAuthMethod = { id: string; type: "oauth"; label: string; form?: FormFields }

export type IntegrationKeyMethod = { type: "key"; label?: string; form?: FormFields }

export type HarnessCapabilitySnapshot = {
  provider: HarnessProvider
  readiness: HarnessReadiness
  lifecycle: HarnessLifecycle
  actions: HarnessActions
  freshness?: HarnessFreshness
  launchEvidence?: HarnessLaunchEvidence
}

export type HarnessSnapshotResponse = { data: HarnessSnapshot }

export type HarnessLogResponse = { data: Array<HarnessLogEntry> }

export type FormInfo1 = { id: string; sessionID: string; title: string; metadata?: FormMetadata1; fields: FormFields2 }

export type ConfigPublicEntry = ConfigPublicDocument | { type: "directory"; path: string }

export type SessionMessageInfo =
  | SessionMessageAgentSelected
  | SessionMessageModelSelected
  | SessionMessageLocationSwitched
  | SessionMessageUser
  | SessionMessageSynthetic
  | SessionMessageSystem
  | SessionMessageSkill
  | SessionMessageShell
  | SessionMessageAssistant
  | SessionMessageCompaction
  | SessionMessageIdle

export type SessionMessageContentUpdated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "session.message.content.updated"
  durable: { aggregateID: string; seq: number; version: 1 }
  location?: LocationRef
  data: { sessionID: string; messageID: string; content: Array<SessionMessageAssistantContentEncoded> }
}

export type IntegrationMethod =
  | IntegrationOAuthMethod
  | IntegrationCommandMethod
  | IntegrationKeyMethod
  | IntegrationEnvMethod

export type HarnessCapabilitiesResponse = { data: Array<HarnessCapabilitySnapshot> }

export type HarnessDetail = { snapshot: HarnessSnapshot; capability: HarnessCapabilitySnapshot }

export type FormCreated = {
  id: string
  created: number
  metadata?: { [x: string]: any }
  type: "form.created"
  location?: LocationRef
  data: { form: FormInfo1 }
}

export type SessionTransferData = { info: SessionInfo; messages: Array<SessionMessageInfo> }

export type SessionMessagesResponse = {
  data: Array<SessionMessageInfo>
  cursor: { previous?: string | null; next?: string | null }
}

export type SessionEventDurableLog =
  | SessionCreated
  | SessionAgentSelected
  | SessionModelSelected
  | SessionMoved
  | SessionRenamed
  | SessionMetadataUpdated
  | SessionResumeRequested
  | SessionPermissions
  | SessionViewed
  | SessionDeleted
  | SessionInboxDelivered
  | SessionInboxEnqueued
  | SessionInboxCancelled
  | SessionInboxDeliveryChanged
  | SessionExecutionStarted
  | SessionExecutionSucceeded
  | SessionExecutionFailed
  | SessionExecutionInterrupted
  | SessionInstructionsUpdated
  | SessionContextReceipted
  | SessionSynthetic
  | SessionSkillActivated
  | SessionShellStarted
  | SessionShellEnded
  | SessionStepStarted
  | SessionStepStreamed
  | SessionStepEnded
  | SessionStepFailed
  | SessionTextStarted
  | SessionTextEnded
  | SessionReasoningStarted
  | SessionReasoningEnded
  | SessionToolInputStarted
  | SessionToolInputEnded
  | SessionToolCalled
  | SessionToolSuccess
  | SessionToolFailed
  | SessionRetryScheduled
  | SessionCompactionStarted
  | SessionCompactionEnded
  | SessionCompactionFailed
  | SessionRevertStaged
  | SessionRevertCleared
  | SessionRevertCommitted
  | SessionUsageRecorded
  | SessionMessageContentUpdated
  | {
      id: string
      created: number
      metadata?: { [x: string]: any }
      type: "session.forked"
      durable: { aggregateID: string; seq: number; version: 2 }
      location?: LocationRef
      data: {
        sessionID: string
        parentID: string
        boundary: { type: "before"; messageID: string } | { type: "through"; messageID: string }
        instructions?: { [x: string]: string }
        instructionEntries?: InstructionEntrySnapshot
      }
    }
  | {
      id: string
      created: number
      metadata?: { [x: string]: any }
      type: "session.forked"
      durable: { aggregateID: string; seq: number; version: 3 }
      location?: LocationRef
      data: {
        sessionID: string
        parentID: string
        boundary: SessionForkBoundary
        appended?: { question: string; answer: string; agent: string; model: ModelRef }
        agent?: string
        model?: ModelRef
        instructions?: { [x: string]: string }
        instructionEntries?: InstructionEntrySnapshot
      }
    }

export type IntegrationInfo = {
  id: string
  name: string
  metadata?: { [x: string]: any }
  methods: Array<IntegrationMethod>
  connections: Array<ConnectionInfo>
}

export type HarnessDetailResponse = { data: HarnessDetail }

export type V2Event =
  | LocationShutdown
  | ModelsDevRefreshed
  | CredentialUpdated
  | CredentialSwitched
  | IntegrationUpdated
  | ProviderUpdated
  | ModelUpdated
  | AgentUpdated
  | SessionCreated
  | SessionAgentSelected
  | SessionModelSelected
  | SessionMoved
  | SessionRenamed
  | SessionPromptSuggestion
  | SessionMetadataUpdated
  | SessionResumeRequested
  | SessionPermissions
  | SessionViewed
  | SessionUsageUpdated
  | SessionDeleted
  | SessionForked
  | SessionInboxDelivered
  | SessionInboxEnqueued
  | SessionInboxCancelled
  | SessionInboxDeliveryChanged
  | SessionExecutionStarted
  | SessionExecutionSucceeded
  | SessionExecutionFailed
  | SessionExecutionInterrupted
  | SessionInstructionsUpdated
  | SessionContextReceipted
  | SessionSynthetic
  | SessionSkillActivated
  | SessionShellStarted
  | SessionShellEnded
  | SessionWatchStarted
  | SessionWatchUpdated
  | SessionStepStarted
  | SessionStepStreamed
  | SessionStepEnded
  | SessionStepFailed
  | SessionTextStarted
  | SessionTextDelta
  | SessionTextEnded
  | SessionReasoningStarted
  | SessionReasoningDelta
  | SessionReasoningEnded
  | SessionToolInputStarted
  | SessionToolInputDelta
  | SessionToolInputEnded
  | SessionToolCalled
  | SessionToolProgress
  | SessionToolSuccess
  | SessionToolFailed
  | SessionRetryScheduled
  | SessionCompactionStarted
  | SessionCompactionDelta
  | SessionCompactionEnded
  | SessionCompactionFailed
  | SessionRevertStaged
  | SessionRevertCleared
  | SessionRevertCommitted
  | HarnessBound
  | HarnessConversationIdentified
  | HarnessLaunchAdmitted
  | HarnessLaunchEnded
  | HarnessLaunchRecoveryRequired
  | HarnessRunAdmitted
  | HarnessRunDispatchIntended
  | HarnessRunDispatchAcknowledged
  | HarnessRunDispatchIndeterminate
  | HarnessRunTerminalized
  | HarnessTranscriptAppended
  | HarnessInteractionRequested
  | HarnessInteractionResolved
  | HarnessInteractionCancelled
  | HarnessWorkObserved
  | HarnessWorkSettled
  | FilesystemChanged
  | FilesystemEdited
  | CodeviewCommand
  | CodeviewAcked
  | ReferenceUpdated
  | PermissionAsked
  | PermissionReplied
  | PluginUpdated
  | ProjectUpdated
  | WorktreeUpdated
  | WorktreeResolved
  | CommandUpdated
  | ConfigUpdated
  | SkillUpdated
  | SettingsUpdated
  | PtyCreated
  | PtyUpdated
  | PtyExited
  | PtyDeleted
  | PersistentPtyAdded
  | PersistentPtyRemoved
  | ShellCreated
  | ShellExited
  | ShellDeleted
  | FormCreated
  | FormReplied
  | FormCancelled
  | WebsearchUpdated
  | TaskUpdated
  | MailboxSent
  | MailboxRead
  | ChannelCreated
  | ChannelUpdated
  | ChannelDeleted
  | ChannelPosted
  | ChannelRead
  | WorkflowRunUpdated
  | WorkflowStepUpdated
  | TeamUpdated
  | SessionStatusUpdated
  | SessionIdle
  | InstallationUpdated
  | InstallationUpdateAvailable
  | VcsBranchUpdated
  | McpStatusChanged
  | McpResourcesChanged
  | V2EventRpc
  | V2EventServerConnected

export type SessionLogItem = SessionEventDurableLog | EventLogSynced

export type SessionEventDurable = SessionEventDurableLog

export type InvalidRequestError = {
  readonly _tag: "InvalidRequestError"
  readonly message: string
  readonly kind?: string | undefined
  readonly field?: string | undefined
}
export const isInvalidRequestError = (value: unknown): value is InvalidRequestError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "InvalidRequestError"

export type UnauthorizedError = { readonly _tag: "UnauthorizedError"; readonly message: string }
export const isUnauthorizedError = (value: unknown): value is UnauthorizedError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "UnauthorizedError"

export type ServiceUnavailableError = {
  readonly _tag: "ServiceUnavailableError"
  readonly message: string
  readonly service?: string | undefined
}
export const isServiceUnavailableError = (value: unknown): value is ServiceUnavailableError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ServiceUnavailableError"

export type AgentNotFoundError = {
  readonly _tag: "AgentNotFoundError"
  readonly agentID: string
  readonly message: string
}
export const isAgentNotFoundError = (value: unknown): value is AgentNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "AgentNotFoundError"

export type SessionNotFoundError = {
  readonly _tag: "SessionNotFoundError"
  readonly sessionID: string
  readonly message: string
}
export const isSessionNotFoundError = (value: unknown): value is SessionNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "SessionNotFoundError"

export type ConflictError = {
  readonly _tag: "ConflictError"
  readonly message: string
  readonly resource?: string | undefined
}
export const isConflictError = (value: unknown): value is ConflictError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ConflictError"

export type InvalidCursorError = { readonly _tag: "InvalidCursorError"; readonly message: string }
export const isInvalidCursorError = (value: unknown): value is InvalidCursorError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "InvalidCursorError"

export type UnknownError = {
  readonly _tag: "UnknownError"
  readonly message: string
  readonly ref?: string | undefined
}
export const isUnknownError = (value: unknown): value is UnknownError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "UnknownError"

export type MessageNotFoundError = {
  readonly _tag: "MessageNotFoundError"
  readonly sessionID: string
  readonly messageID: string
  readonly message: string
}
export const isMessageNotFoundError = (value: unknown): value is MessageNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "MessageNotFoundError"

export type CommandNotFoundError = {
  readonly _tag: "CommandNotFoundError"
  readonly command: string
  readonly message: string
}
export const isCommandNotFoundError = (value: unknown): value is CommandNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "CommandNotFoundError"

export type CommandExecutionError = {
  readonly _tag: "CommandExecutionError"
  readonly command: string
  readonly message: string
}
export const isCommandExecutionError = (value: unknown): value is CommandExecutionError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "CommandExecutionError"

export type SkillNotFoundError = {
  readonly _tag: "SkillNotFoundError"
  readonly skill: string
  readonly message: string
}
export const isSkillNotFoundError = (value: unknown): value is SkillNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "SkillNotFoundError"

export type SessionBusyError = {
  readonly _tag: "SessionBusyError"
  readonly sessionID: string
  readonly message: string
}
export const isSessionBusyError = (value: unknown): value is SessionBusyError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "SessionBusyError"

export type InstructionEntryValueTooLargeError = {
  readonly _tag: "InstructionEntryValueTooLargeError"
  readonly actualBytes: number
  readonly maxBytes: number
  readonly message: string
}
export const isInstructionEntryValueTooLargeError = (value: unknown): value is InstructionEntryValueTooLargeError =>
  typeof value === "object" &&
  value !== null &&
  "_tag" in value &&
  value["_tag"] === "InstructionEntryValueTooLargeError"

export type FormNotFoundError = { readonly _tag: "FormNotFoundError"; readonly id: string; readonly message: string }
export const isFormNotFoundError = (value: unknown): value is FormNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "FormNotFoundError"

export type FormInvalidAnswerError = {
  readonly _tag: "FormInvalidAnswerError"
  readonly id: string
  readonly message: string
}
export const isFormInvalidAnswerError = (value: unknown): value is FormInvalidAnswerError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "FormInvalidAnswerError"

export type FormAlreadySettledError = {
  readonly _tag: "FormAlreadySettledError"
  readonly id: string
  readonly message: string
}
export const isFormAlreadySettledError = (value: unknown): value is FormAlreadySettledError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "FormAlreadySettledError"

export type ProviderNotFoundError = {
  readonly _tag: "ProviderNotFoundError"
  readonly providerID: string
  readonly message: string
}
export const isProviderNotFoundError = (value: unknown): value is ProviderNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ProviderNotFoundError"

export type IntegrationNotFoundError = {
  readonly _tag: "IntegrationNotFoundError"
  readonly integrationID: string
  readonly message: string
}
export const isIntegrationNotFoundError = (value: unknown): value is IntegrationNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "IntegrationNotFoundError"

export type IntegrationAttemptNotFoundError = {
  readonly _tag: "IntegrationAttemptNotFoundError"
  readonly integrationID: string
  readonly attemptID: string
  readonly message: string
}
export const isIntegrationAttemptNotFoundError = (value: unknown): value is IntegrationAttemptNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "IntegrationAttemptNotFoundError"

export type IntegrationMethodNotFoundError = {
  readonly _tag: "IntegrationMethodNotFoundError"
  readonly integrationID: string
  readonly methodID: string
  readonly message: string
}
export const isIntegrationMethodNotFoundError = (value: unknown): value is IntegrationMethodNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "IntegrationMethodNotFoundError"

export type McpServerNotFoundError = {
  readonly _tag: "McpServerNotFoundError"
  readonly server: string
  readonly message: string
}
export const isMcpServerNotFoundError = (value: unknown): value is McpServerNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "McpServerNotFoundError"

export type ProjectNotFoundError = {
  readonly _tag: "ProjectNotFoundError"
  readonly projectID: string
  readonly message: string
}
export const isProjectNotFoundError = (value: unknown): value is ProjectNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ProjectNotFoundError"

export type PermissionNotFoundError = {
  readonly _tag: "PermissionNotFoundError"
  readonly requestID: string
  readonly message: string
}
export const isPermissionNotFoundError = (value: unknown): value is PermissionNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "PermissionNotFoundError"

export type FileNotFoundError = { readonly _tag: "FileNotFoundError"; readonly path: string; readonly message: string }
export const isFileNotFoundError = (value: unknown): value is FileNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "FileNotFoundError"

export type RpcError = {
  readonly _tag: "RpcError"
  readonly type: string
  readonly message: string
  readonly data?: unknown | undefined
}
export const isRpcError = (value: unknown): value is RpcError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "RpcError"

export type RpcInternalError = {
  readonly _tag: "RpcInternalError"
  readonly type: "rpc.internal" | "rpc.invalid_output"
  readonly message: string
  readonly data?: unknown | undefined
}
export const isRpcInternalError = (value: unknown): value is RpcInternalError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "RpcInternalError"

export type PtyNotFoundError = { readonly _tag: "PtyNotFoundError"; readonly ptyID: string; readonly message: string }
export const isPtyNotFoundError = (value: unknown): value is PtyNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "PtyNotFoundError"

export type ForbiddenError = { readonly _tag: "ForbiddenError"; readonly message: string }
export const isForbiddenError = (value: unknown): value is ForbiddenError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ForbiddenError"

export type ShellNotFoundError = { readonly _tag: "ShellNotFoundError"; readonly id: string; readonly message: string }
export const isShellNotFoundError = (value: unknown): value is ShellNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ShellNotFoundError"

export type WorktreeError = {
  readonly name: "WorktreeError"
  readonly data: { readonly message: string; readonly forceRequired?: boolean | undefined }
}
export const isWorktreeError = (value: unknown): value is WorktreeError =>
  typeof value === "object" && value !== null && "name" in value && value["name"] === "WorktreeError"

export type RepoSetNotFoundError = {
  readonly _tag: "RepoSetNotFoundError"
  readonly id: string
  readonly message: string
}
export const isRepoSetNotFoundError = (value: unknown): value is RepoSetNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "RepoSetNotFoundError"

export type RepoSetStartError = {
  readonly _tag: "RepoSetStartError"
  readonly projectID: string
  readonly message: string
  readonly rolledBack: ReadonlyArray<string>
  readonly rollbackFailed: ReadonlyArray<string>
}
export const isRepoSetStartError = (value: unknown): value is RepoSetStartError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "RepoSetStartError"

export type ConfigInvalidError = {
  readonly _tag: "ConfigInvalidError"
  readonly path: string
  readonly message: string
}
export const isConfigInvalidError = (value: unknown): value is ConfigInvalidError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ConfigInvalidError"

export type ConfigGlobalInvalidError = {
  readonly _tag: "ConfigGlobalInvalidError"
  readonly file: string
  readonly message: string
}
export const isConfigGlobalInvalidError = (value: unknown): value is ConfigGlobalInvalidError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ConfigGlobalInvalidError"

export type TaskNotFoundError = {
  readonly _tag: "TaskNotFoundError"
  readonly taskID: string
  readonly message: string
}
export const isTaskNotFoundError = (value: unknown): value is TaskNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "TaskNotFoundError"

export type ChannelNotFoundError = {
  readonly _tag: "ChannelNotFoundError"
  readonly channel: string
  readonly message: string
}
export const isChannelNotFoundError = (value: unknown): value is ChannelNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "ChannelNotFoundError"

export type WorkflowRunNotFoundError = {
  readonly _tag: "WorkflowRunNotFoundError"
  readonly runID: string
  readonly message: string
}
export const isWorkflowRunNotFoundError = (value: unknown): value is WorkflowRunNotFoundError =>
  typeof value === "object" && value !== null && "_tag" in value && value["_tag"] === "WorkflowRunNotFoundError"

export type ServerInfoOutput = ServerInfo

export type LocationGetInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type LocationGetOutput = LocationPublicInfo

export type LocationReloadOutput = void

export type AgentListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type AgentListOutput = { location: LocationPublicRef; data: Array<AgentInfo> }

export type AgentGetInput = {
  readonly agentID: { readonly agentID: string }["agentID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type AgentGetOutput = { location: LocationPublicRef; data: AgentInfo }

export type AgentSaveInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly sessionID: {
    readonly sessionID: string
    readonly id: string
    readonly scope: "project" | "global"
    readonly description?: string
  }["sessionID"]
  readonly id: {
    readonly sessionID: string
    readonly id: string
    readonly scope: "project" | "global"
    readonly description?: string
  }["id"]
  readonly scope: {
    readonly sessionID: string
    readonly id: string
    readonly scope: "project" | "global"
    readonly description?: string
  }["scope"]
  readonly description?: {
    readonly sessionID: string
    readonly id: string
    readonly scope: "project" | "global"
    readonly description?: string
  }["description"]
}

export type AgentSaveOutput = { location: LocationPublicRef; data: AgentInfo }

export type AgentUpdateInput = {
  readonly agentID: { readonly agentID: string }["agentID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly description?: {
    readonly description?: string
    readonly system?: string
    readonly color?: string
    readonly steps?: number
    readonly timeout?: number
  }["description"]
  readonly system?: {
    readonly description?: string
    readonly system?: string
    readonly color?: string
    readonly steps?: number
    readonly timeout?: number
  }["system"]
  readonly color?: {
    readonly description?: string
    readonly system?: string
    readonly color?: string
    readonly steps?: number
    readonly timeout?: number
  }["color"]
  readonly steps?: {
    readonly description?: string
    readonly system?: string
    readonly color?: string
    readonly steps?: number
    readonly timeout?: number
  }["steps"]
  readonly timeout?: {
    readonly description?: string
    readonly system?: string
    readonly color?: string
    readonly steps?: number
    readonly timeout?: number
  }["timeout"]
}

export type AgentUpdateOutput = { location: LocationPublicRef; data: AgentInfo }

export type PluginListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type PluginListOutput = { location: LocationPublicRef; data: Array<PluginInfo> }

export type PluginCheckInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly target?: { readonly target?: string | undefined }["target"]
}

export type PluginCheckOutput = { location: LocationPublicRef; data: Array<PluginInfo> }

export type PluginUpdateInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly targets: { readonly targets: ReadonlyArray<string> }["targets"]
}

export type PluginUpdateOutput = void

export type SessionListInput = {
  readonly limit?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["limit"]
  readonly order?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["order"]
  readonly search?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["search"]
  readonly parentID?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["parentID"]
  readonly directory?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["directory"]
  readonly project?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["project"]
  readonly subpath?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["subpath"]
  readonly cursor?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly search?: string | undefined
    readonly parentID?: string | null | undefined
    readonly directory?: string | undefined
    readonly project?: string | undefined
    readonly subpath?: string | undefined
    readonly cursor?: string | undefined
  }["cursor"]
}

export type SessionListOutput = SessionsResponse

export type SessionStatsInput = {
  readonly from?: {
    readonly from?: number | undefined
    readonly to?: number | undefined
    readonly project?: string | undefined
    readonly timezone?: string | undefined
    readonly tools?: "none" | "summary" | "detail" | undefined
  }["from"]
  readonly to?: {
    readonly from?: number | undefined
    readonly to?: number | undefined
    readonly project?: string | undefined
    readonly timezone?: string | undefined
    readonly tools?: "none" | "summary" | "detail" | undefined
  }["to"]
  readonly project?: {
    readonly from?: number | undefined
    readonly to?: number | undefined
    readonly project?: string | undefined
    readonly timezone?: string | undefined
    readonly tools?: "none" | "summary" | "detail" | undefined
  }["project"]
  readonly timezone?: {
    readonly from?: number | undefined
    readonly to?: number | undefined
    readonly project?: string | undefined
    readonly timezone?: string | undefined
    readonly tools?: "none" | "summary" | "detail" | undefined
  }["timezone"]
  readonly tools?: {
    readonly from?: number | undefined
    readonly to?: number | undefined
    readonly project?: string | undefined
    readonly timezone?: string | undefined
    readonly tools?: "none" | "summary" | "detail" | undefined
  }["tools"]
}

export type SessionStatsOutput = { data: SessionStatsInfo }["data"]

export type SessionCreateInput = {
  readonly id?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["id"]
  readonly title?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["title"]
  readonly agent?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["agent"]
  readonly model?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["model"]
  readonly location?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["location"]
  readonly metadata?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["metadata"]
  readonly permissions?: {
    readonly id?: string | null
    readonly title?: string | null
    readonly agent?: string | null
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly location?: { readonly directory: string } | null
    readonly metadata?: { readonly [x: string]: JsonValue } | null
    readonly permissions?: ReadonlyArray<{
      readonly action: string
      readonly resource: string
      readonly effect: "allow" | "deny" | "ask"
    }> | null
  }["permissions"]
}

export type SessionCreateOutput = { data: SessionInfo }["data"]

export type SessionImportInput = {
  readonly info: {
    readonly info: {
      readonly id: string
      readonly executionKind?: "native" | "harness"
      readonly harness?: { readonly provider: "codex" | "claude" }
      readonly parentID?: string
      readonly fork?: {
        readonly sessionID: string
        readonly boundary:
          | { readonly type: "empty" }
          | { readonly type: "before"; readonly messageID: string }
          | { readonly type: "through"; readonly messageID: string }
      }
      readonly projectID: string
      readonly agent?: string
      readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
      readonly cost: number
      readonly tokens: {
        readonly input: number
        readonly output: number
        readonly reasoning: number
        readonly cache: { readonly read: number; readonly write: number }
      }
      readonly outcome?: "succeeded" | "failed" | "interrupted"
      readonly time: {
        readonly created: number
        readonly updated: number
        readonly idle?: number
        readonly viewed?: number
        readonly archived?: number
      }
      readonly title?: string
      readonly subpath?: string
      readonly metadata?: { readonly [x: string]: JsonValue }
      readonly permissions?: ReadonlyArray<{
        readonly action: string
        readonly resource: string
        readonly effect: "allow" | "deny" | "ask"
      }>
      readonly revert?: {
        readonly messageID: string
        readonly partID?: string
        readonly snapshot?: string
        readonly files?: ReadonlyArray<{
          readonly file: string
          readonly patch: string
          readonly additions: number
          readonly deletions: number
          readonly status: "added" | "deleted" | "modified"
        }>
        readonly conflicts?: ReadonlyArray<string>
      }
      readonly location: { readonly directory: string }
    }
    readonly messages: ReadonlyArray<
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "agent-switched"
          readonly agent: string
          readonly previous?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "model-switched"
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly previous?: { readonly id: string; readonly providerID: string; readonly variant?: string }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "location-switched"
          readonly projectID?: string
          readonly subpath?: string
          readonly location: { readonly directory: string }
          readonly previous?: {
            readonly location: { readonly directory: string }
            readonly projectID?: string
            readonly subpath?: string
          } | null
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly files?: ReadonlyArray<{
            readonly data: string
            readonly mime: string
            readonly source: { readonly type: "inline" } | { readonly type: "uri"; readonly uri: string }
            readonly name?: string
            readonly description?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly agents?: ReadonlyArray<{
            readonly name: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly skills?: ReadonlyArray<{
            readonly id: string
            readonly name: string
            readonly text?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly type: "user"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly description?: string
          readonly type: "synthetic"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "system"
          readonly text: string
          readonly description?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "skill"
          readonly skill: string
          readonly name: string
          readonly text: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly completed?: number }
          readonly type: "shell"
          readonly shellID: string
          readonly command: string
          readonly status: "running" | "exited" | "timeout" | "killed"
          readonly exit?: number | "Infinity" | "-Infinity" | "NaN"
          readonly output?: {
            readonly output: string
            readonly cursor: number
            readonly size: number
            readonly truncated: boolean
          }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly streamed?: number; readonly completed?: number }
          readonly type: "assistant"
          readonly agent: string
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly content: ReadonlyArray<
            | { readonly type: "text"; readonly text: string; readonly state?: { readonly [x: string]: JsonValue } }
            | {
                readonly type: "reasoning"
                readonly text: string
                readonly state?: { readonly [x: string]: JsonValue }
                readonly time?: { readonly created: number; readonly completed?: number }
              }
            | {
                readonly type: "tool"
                readonly id: string
                readonly name: string
                readonly executed?: boolean
                readonly providerState?: { readonly [x: string]: JsonValue }
                readonly providerResultState?: { readonly [x: string]: JsonValue }
                readonly state:
                  | { readonly status: "streaming"; readonly input: string }
                  | {
                      readonly status: "running"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly metadata: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "completed"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly content: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "error"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly error: { readonly type: string; readonly message: string; readonly status?: number }
                      readonly content?: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                readonly time: { readonly created: number; readonly ran?: number; readonly completed?: number }
              }
          >
          readonly snapshot?: {
            readonly start?: string
            readonly end?: string
            readonly files?: ReadonlyArray<string>
            readonly failed?: boolean
          }
          readonly finish?: "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"
          readonly rawFinish?: string
          readonly providerState?: { readonly [x: string]: JsonValue }
          readonly cost?: number
          readonly tokens?: {
            readonly input: number
            readonly output: number
            readonly reasoning: number
            readonly cache: { readonly read: number; readonly write: number }
          }
          readonly error?: { readonly type: string; readonly message: string; readonly status?: number }
          readonly retry?: {
            readonly attempt: number
            readonly at: number
            readonly error: { readonly type: string; readonly message: string; readonly status?: number }
          }
        }
      | (
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "running"
              readonly reason: "auto" | "manual"
              readonly summary: string
              readonly recent: string
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "completed"
              readonly reason: "auto" | "manual"
              readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
              readonly providerState?: { readonly [x: string]: JsonValue }
              readonly summary: string
              readonly recent: string
              readonly providerContext?: {
                readonly version: 1
                readonly provenance: {
                  readonly providerID: string
                  readonly provider: string
                  readonly modelID: string
                  readonly route: string
                  readonly protocol: string
                  readonly endpoint: string
                }
                readonly messages: JsonValue
              }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "failed"
              readonly reason: "auto" | "manual"
              readonly error: { readonly type: string; readonly message: string; readonly status?: number }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
        )
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "idle"
          readonly outcome: "succeeded" | "failed" | "interrupted"
        }
    >
    readonly location?: { readonly directory: string } | null
  }["info"]
  readonly messages: {
    readonly info: {
      readonly id: string
      readonly executionKind?: "native" | "harness"
      readonly harness?: { readonly provider: "codex" | "claude" }
      readonly parentID?: string
      readonly fork?: {
        readonly sessionID: string
        readonly boundary:
          | { readonly type: "empty" }
          | { readonly type: "before"; readonly messageID: string }
          | { readonly type: "through"; readonly messageID: string }
      }
      readonly projectID: string
      readonly agent?: string
      readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
      readonly cost: number
      readonly tokens: {
        readonly input: number
        readonly output: number
        readonly reasoning: number
        readonly cache: { readonly read: number; readonly write: number }
      }
      readonly outcome?: "succeeded" | "failed" | "interrupted"
      readonly time: {
        readonly created: number
        readonly updated: number
        readonly idle?: number
        readonly viewed?: number
        readonly archived?: number
      }
      readonly title?: string
      readonly subpath?: string
      readonly metadata?: { readonly [x: string]: JsonValue }
      readonly permissions?: ReadonlyArray<{
        readonly action: string
        readonly resource: string
        readonly effect: "allow" | "deny" | "ask"
      }>
      readonly revert?: {
        readonly messageID: string
        readonly partID?: string
        readonly snapshot?: string
        readonly files?: ReadonlyArray<{
          readonly file: string
          readonly patch: string
          readonly additions: number
          readonly deletions: number
          readonly status: "added" | "deleted" | "modified"
        }>
        readonly conflicts?: ReadonlyArray<string>
      }
      readonly location: { readonly directory: string }
    }
    readonly messages: ReadonlyArray<
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "agent-switched"
          readonly agent: string
          readonly previous?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "model-switched"
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly previous?: { readonly id: string; readonly providerID: string; readonly variant?: string }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "location-switched"
          readonly projectID?: string
          readonly subpath?: string
          readonly location: { readonly directory: string }
          readonly previous?: {
            readonly location: { readonly directory: string }
            readonly projectID?: string
            readonly subpath?: string
          } | null
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly files?: ReadonlyArray<{
            readonly data: string
            readonly mime: string
            readonly source: { readonly type: "inline" } | { readonly type: "uri"; readonly uri: string }
            readonly name?: string
            readonly description?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly agents?: ReadonlyArray<{
            readonly name: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly skills?: ReadonlyArray<{
            readonly id: string
            readonly name: string
            readonly text?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly type: "user"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly description?: string
          readonly type: "synthetic"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "system"
          readonly text: string
          readonly description?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "skill"
          readonly skill: string
          readonly name: string
          readonly text: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly completed?: number }
          readonly type: "shell"
          readonly shellID: string
          readonly command: string
          readonly status: "running" | "exited" | "timeout" | "killed"
          readonly exit?: number | "Infinity" | "-Infinity" | "NaN"
          readonly output?: {
            readonly output: string
            readonly cursor: number
            readonly size: number
            readonly truncated: boolean
          }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly streamed?: number; readonly completed?: number }
          readonly type: "assistant"
          readonly agent: string
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly content: ReadonlyArray<
            | { readonly type: "text"; readonly text: string; readonly state?: { readonly [x: string]: JsonValue } }
            | {
                readonly type: "reasoning"
                readonly text: string
                readonly state?: { readonly [x: string]: JsonValue }
                readonly time?: { readonly created: number; readonly completed?: number }
              }
            | {
                readonly type: "tool"
                readonly id: string
                readonly name: string
                readonly executed?: boolean
                readonly providerState?: { readonly [x: string]: JsonValue }
                readonly providerResultState?: { readonly [x: string]: JsonValue }
                readonly state:
                  | { readonly status: "streaming"; readonly input: string }
                  | {
                      readonly status: "running"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly metadata: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "completed"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly content: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "error"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly error: { readonly type: string; readonly message: string; readonly status?: number }
                      readonly content?: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                readonly time: { readonly created: number; readonly ran?: number; readonly completed?: number }
              }
          >
          readonly snapshot?: {
            readonly start?: string
            readonly end?: string
            readonly files?: ReadonlyArray<string>
            readonly failed?: boolean
          }
          readonly finish?: "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"
          readonly rawFinish?: string
          readonly providerState?: { readonly [x: string]: JsonValue }
          readonly cost?: number
          readonly tokens?: {
            readonly input: number
            readonly output: number
            readonly reasoning: number
            readonly cache: { readonly read: number; readonly write: number }
          }
          readonly error?: { readonly type: string; readonly message: string; readonly status?: number }
          readonly retry?: {
            readonly attempt: number
            readonly at: number
            readonly error: { readonly type: string; readonly message: string; readonly status?: number }
          }
        }
      | (
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "running"
              readonly reason: "auto" | "manual"
              readonly summary: string
              readonly recent: string
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "completed"
              readonly reason: "auto" | "manual"
              readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
              readonly providerState?: { readonly [x: string]: JsonValue }
              readonly summary: string
              readonly recent: string
              readonly providerContext?: {
                readonly version: 1
                readonly provenance: {
                  readonly providerID: string
                  readonly provider: string
                  readonly modelID: string
                  readonly route: string
                  readonly protocol: string
                  readonly endpoint: string
                }
                readonly messages: JsonValue
              }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "failed"
              readonly reason: "auto" | "manual"
              readonly error: { readonly type: string; readonly message: string; readonly status?: number }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
        )
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "idle"
          readonly outcome: "succeeded" | "failed" | "interrupted"
        }
    >
    readonly location?: { readonly directory: string } | null
  }["messages"]
  readonly location?: {
    readonly info: {
      readonly id: string
      readonly executionKind?: "native" | "harness"
      readonly harness?: { readonly provider: "codex" | "claude" }
      readonly parentID?: string
      readonly fork?: {
        readonly sessionID: string
        readonly boundary:
          | { readonly type: "empty" }
          | { readonly type: "before"; readonly messageID: string }
          | { readonly type: "through"; readonly messageID: string }
      }
      readonly projectID: string
      readonly agent?: string
      readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
      readonly cost: number
      readonly tokens: {
        readonly input: number
        readonly output: number
        readonly reasoning: number
        readonly cache: { readonly read: number; readonly write: number }
      }
      readonly outcome?: "succeeded" | "failed" | "interrupted"
      readonly time: {
        readonly created: number
        readonly updated: number
        readonly idle?: number
        readonly viewed?: number
        readonly archived?: number
      }
      readonly title?: string
      readonly subpath?: string
      readonly metadata?: { readonly [x: string]: JsonValue }
      readonly permissions?: ReadonlyArray<{
        readonly action: string
        readonly resource: string
        readonly effect: "allow" | "deny" | "ask"
      }>
      readonly revert?: {
        readonly messageID: string
        readonly partID?: string
        readonly snapshot?: string
        readonly files?: ReadonlyArray<{
          readonly file: string
          readonly patch: string
          readonly additions: number
          readonly deletions: number
          readonly status: "added" | "deleted" | "modified"
        }>
        readonly conflicts?: ReadonlyArray<string>
      }
      readonly location: { readonly directory: string }
    }
    readonly messages: ReadonlyArray<
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "agent-switched"
          readonly agent: string
          readonly previous?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "model-switched"
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly previous?: { readonly id: string; readonly providerID: string; readonly variant?: string }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "location-switched"
          readonly projectID?: string
          readonly subpath?: string
          readonly location: { readonly directory: string }
          readonly previous?: {
            readonly location: { readonly directory: string }
            readonly projectID?: string
            readonly subpath?: string
          } | null
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly files?: ReadonlyArray<{
            readonly data: string
            readonly mime: string
            readonly source: { readonly type: "inline" } | { readonly type: "uri"; readonly uri: string }
            readonly name?: string
            readonly description?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly agents?: ReadonlyArray<{
            readonly name: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly skills?: ReadonlyArray<{
            readonly id: string
            readonly name: string
            readonly text?: string
            readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
          }>
          readonly type: "user"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly text: string
          readonly description?: string
          readonly type: "synthetic"
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "system"
          readonly text: string
          readonly description?: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "skill"
          readonly skill: string
          readonly name: string
          readonly text: string
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly completed?: number }
          readonly type: "shell"
          readonly shellID: string
          readonly command: string
          readonly status: "running" | "exited" | "timeout" | "killed"
          readonly exit?: number | "Infinity" | "-Infinity" | "NaN"
          readonly output?: {
            readonly output: string
            readonly cursor: number
            readonly size: number
            readonly truncated: boolean
          }
        }
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number; readonly streamed?: number; readonly completed?: number }
          readonly type: "assistant"
          readonly agent: string
          readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
          readonly content: ReadonlyArray<
            | { readonly type: "text"; readonly text: string; readonly state?: { readonly [x: string]: JsonValue } }
            | {
                readonly type: "reasoning"
                readonly text: string
                readonly state?: { readonly [x: string]: JsonValue }
                readonly time?: { readonly created: number; readonly completed?: number }
              }
            | {
                readonly type: "tool"
                readonly id: string
                readonly name: string
                readonly executed?: boolean
                readonly providerState?: { readonly [x: string]: JsonValue }
                readonly providerResultState?: { readonly [x: string]: JsonValue }
                readonly state:
                  | { readonly status: "streaming"; readonly input: string }
                  | {
                      readonly status: "running"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly metadata: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "completed"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly content: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                  | {
                      readonly status: "error"
                      readonly input: { readonly [x: string]: JsonValue }
                      readonly error: { readonly type: string; readonly message: string; readonly status?: number }
                      readonly content?: readonly [
                        (
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        ),
                        ...Array<
                          | { readonly type: "text"; readonly text: string }
                          | {
                              readonly type: "file"
                              readonly uri: string
                              readonly mime: string
                              readonly name?: string | null
                            }
                        >,
                      ]
                      readonly metadata?: { readonly [x: string]: JsonValue }
                    }
                readonly time: { readonly created: number; readonly ran?: number; readonly completed?: number }
              }
          >
          readonly snapshot?: {
            readonly start?: string
            readonly end?: string
            readonly files?: ReadonlyArray<string>
            readonly failed?: boolean
          }
          readonly finish?: "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"
          readonly rawFinish?: string
          readonly providerState?: { readonly [x: string]: JsonValue }
          readonly cost?: number
          readonly tokens?: {
            readonly input: number
            readonly output: number
            readonly reasoning: number
            readonly cache: { readonly read: number; readonly write: number }
          }
          readonly error?: { readonly type: string; readonly message: string; readonly status?: number }
          readonly retry?: {
            readonly attempt: number
            readonly at: number
            readonly error: { readonly type: string; readonly message: string; readonly status?: number }
          }
        }
      | (
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "running"
              readonly reason: "auto" | "manual"
              readonly summary: string
              readonly recent: string
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "completed"
              readonly reason: "auto" | "manual"
              readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string }
              readonly providerState?: { readonly [x: string]: JsonValue }
              readonly summary: string
              readonly recent: string
              readonly providerContext?: {
                readonly version: 1
                readonly provenance: {
                  readonly providerID: string
                  readonly provider: string
                  readonly modelID: string
                  readonly route: string
                  readonly protocol: string
                  readonly endpoint: string
                }
                readonly messages: JsonValue
              }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
          | {
              readonly type: "compaction"
              readonly id: string
              readonly metadata?: { readonly [x: string]: JsonValue }
              readonly time: { readonly created: number }
              readonly status: "failed"
              readonly reason: "auto" | "manual"
              readonly error: { readonly type: string; readonly message: string; readonly status?: number }
              readonly cost?: number
              readonly tokens?: {
                readonly input: number
                readonly output: number
                readonly reasoning: number
                readonly cache: { readonly read: number; readonly write: number }
              }
            }
        )
      | {
          readonly id: string
          readonly metadata?: { readonly [x: string]: JsonValue }
          readonly time: { readonly created: number }
          readonly type: "idle"
          readonly outcome: "succeeded" | "failed" | "interrupted"
        }
    >
    readonly location?: { readonly directory: string } | null
  }["location"]
}

export type SessionImportOutput = { data: SessionInfo }["data"]

export type SessionNativePreviewInput = {
  readonly source: { readonly source: "claude" | "codex"; readonly content: string }["source"]
  readonly content: { readonly source: "claude" | "codex"; readonly content: string }["content"]
}

export type SessionNativePreviewOutput = { data: SessionNativeImportPreview }["data"]

export type SessionNativeImportInput = {
  readonly source: {
    readonly source: "claude" | "codex"
    readonly content: string
    readonly location?: { readonly directory: string } | undefined
  }["source"]
  readonly content: {
    readonly source: "claude" | "codex"
    readonly content: string
    readonly location?: { readonly directory: string } | undefined
  }["content"]
  readonly location?: {
    readonly source: "claude" | "codex"
    readonly content: string
    readonly location?: { readonly directory: string } | undefined
  }["location"]
}

export type SessionNativeImportOutput = { data: { session: SessionInfo; deduped: boolean } }["data"]

export type SessionExportInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly sanitize?: { readonly sanitize?: boolean | undefined }["sanitize"]
}

export type SessionExportOutput = { data: SessionTransferData }["data"]

export type SessionActiveOutput = { data: { [x: string]: SessionActive } }["data"]

export type SessionGetInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionGetOutput = { data: SessionInfo }["data"]

export type SessionRemoveInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionRemoveOutput = void

export type SessionForkInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly before?: {
    readonly before?: string
    readonly through?: string | null
    readonly appended?: {
      readonly question: string
      readonly answer: string
      readonly agent: string
      readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
    }
  }["before"]
  readonly through?: {
    readonly before?: string
    readonly through?: string | null
    readonly appended?: {
      readonly question: string
      readonly answer: string
      readonly agent: string
      readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
    }
  }["through"]
  readonly appended?: {
    readonly before?: string
    readonly through?: string | null
    readonly appended?: {
      readonly question: string
      readonly answer: string
      readonly agent: string
      readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
    }
  }["appended"]
}

export type SessionForkOutput = { data: SessionInfo }["data"]

export type SessionSwitchAgentInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly agent: { readonly agent: string }["agent"]
}

export type SessionSwitchAgentOutput = void

export type SessionSwitchModelInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly model: {
    readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string }
  }["model"]
}

export type SessionSwitchModelOutput = void

export type SessionUpdateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly title?: {
    readonly title?: string | undefined
    readonly metadata?: { readonly [x: string]: JsonValue } | undefined
    readonly permissions?:
      | ReadonlyArray<{ readonly action: string; readonly resource: string; readonly effect: "allow" | "deny" | "ask" }>
      | undefined
  }["title"]
  readonly metadata?: {
    readonly title?: string | undefined
    readonly metadata?: { readonly [x: string]: JsonValue } | undefined
    readonly permissions?:
      | ReadonlyArray<{ readonly action: string; readonly resource: string; readonly effect: "allow" | "deny" | "ask" }>
      | undefined
  }["metadata"]
  readonly permissions?: {
    readonly title?: string | undefined
    readonly metadata?: { readonly [x: string]: JsonValue } | undefined
    readonly permissions?:
      | ReadonlyArray<{ readonly action: string; readonly resource: string; readonly effect: "allow" | "deny" | "ask" }>
      | undefined
  }["permissions"]
}

export type SessionUpdateOutput = void

export type SessionMoveInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly directory: { readonly directory: string; readonly delivery?: ("steer" | "queue") | undefined }["directory"]
  readonly delivery?: { readonly directory: string; readonly delivery?: ("steer" | "queue") | undefined }["delivery"]
}

export type SessionMoveOutput = void

export type SessionPromptInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["id"]
  readonly text: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["text"]
  readonly files?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["files"]
  readonly agents?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["agents"]
  readonly skills?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["skills"]
  readonly metadata?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["metadata"]
  readonly delivery?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["delivery"]
  readonly resume?: {
    readonly id?: string | null
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["resume"]
}

export type SessionPromptOutput = { data: SessionInboxUser }["data"]

export type SessionCommandInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly name: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["name"]
  readonly text: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["text"]
  readonly files?: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["files"]
  readonly agents?: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["agents"]
  readonly skills?: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["skills"]
  readonly delivery?: {
    readonly name: string
    readonly text: string
    readonly files?: ReadonlyArray<{
      readonly uri: string
      readonly name?: string
      readonly description?: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly agents?: ReadonlyArray<{
      readonly name: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly skills?: ReadonlyArray<{
      readonly id: string
      readonly mention?: { readonly start: number; readonly end: number; readonly text: string }
    }>
    readonly delivery?: ("steer" | "queue") | null
  }["delivery"]
}

export type SessionCommandOutput = void

export type SessionSkillInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id: { readonly id: string; readonly resume?: boolean | undefined }["id"]
  readonly resume?: { readonly id: string; readonly resume?: boolean | undefined }["resume"]
}

export type SessionSkillOutput = void

export type SessionSyntheticInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["id"]
  readonly text: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["text"]
  readonly description?: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["description"]
  readonly metadata?: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["metadata"]
  readonly delivery?: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["delivery"]
  readonly resume?: {
    readonly id?: string | null
    readonly text: string
    readonly description?: string | null
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly delivery?: ("steer" | "queue") | null
    readonly resume?: boolean | null
  }["resume"]
}

export type SessionSyntheticOutput = { data: SessionInboxSynthetic }["data"]

export type SessionShellInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: { readonly id?: string | undefined; readonly command: string }["id"]
  readonly command: { readonly id?: string | undefined; readonly command: string }["command"]
}

export type SessionShellOutput = void

export type SessionCompactInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: { readonly id?: string | undefined; readonly delivery?: ("steer" | "queue") | undefined }["id"]
  readonly delivery?: {
    readonly id?: string | undefined
    readonly delivery?: ("steer" | "queue") | undefined
  }["delivery"]
}

export type SessionCompactOutput = { data: SessionInboxCompaction }["data"]

export type SessionWaitInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionWaitOutput = void

export type SessionRevertStageInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly messageID: { readonly messageID: string; readonly files?: boolean | undefined }["messageID"]
  readonly files?: { readonly messageID: string; readonly files?: boolean | undefined }["files"]
}

export type SessionRevertStageOutput = { data: SessionRevert }["data"]

export type SessionRevertClearInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionRevertClearOutput = void

export type SessionRevertCommitInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionRevertCommitOutput = void

export type SessionContextInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionContextOutput = { data: Array<SessionMessageInfo> }["data"]

export type SessionContextBreakdownInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionContextBreakdownOutput = { data: SessionContextBreakdownInfo }["data"]

export type SessionDiffInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly from?: {
    readonly from?: string | undefined
    readonly to?: string | undefined
    readonly context?: number | undefined
  }["from"]
  readonly to?: {
    readonly from?: string | undefined
    readonly to?: string | undefined
    readonly context?: number | undefined
  }["to"]
  readonly context?: {
    readonly from?: string | undefined
    readonly to?: string | undefined
    readonly context?: number | undefined
  }["context"]
}

export type SessionDiffOutput = { data: Array<FileDiffInfo> }["data"]

export type SessionInboxListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionInboxListOutput = { data: Array<SessionInboxInfo> }["data"]

export type SessionInboxCancelInput = {
  readonly sessionID: { readonly sessionID: string; readonly inboxID: string }["sessionID"]
  readonly inboxID: { readonly sessionID: string; readonly inboxID: string }["inboxID"]
}

export type SessionInboxCancelOutput = void

export type SessionInboxUpdateInput = {
  readonly sessionID: { readonly sessionID: string; readonly inboxID: string }["sessionID"]
  readonly inboxID: { readonly sessionID: string; readonly inboxID: string }["inboxID"]
  readonly delivery: { readonly delivery: "steer" | "queue" }["delivery"]
}

export type SessionInboxUpdateOutput = void

export type SessionInstructionsEntryListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionInstructionsEntryListOutput = { data: Array<InstructionEntryInfo> }["data"]

export type SessionInstructionsEntryPutInput = {
  readonly sessionID: { readonly sessionID: string; readonly key: string }["sessionID"]
  readonly key: { readonly sessionID: string; readonly key: string }["key"]
  readonly value: { readonly value: JsonValue }["value"]
}

export type SessionInstructionsEntryPutOutput = void

export type SessionInstructionsEntryRemoveInput = {
  readonly sessionID: { readonly sessionID: string; readonly key: string }["sessionID"]
  readonly key: { readonly sessionID: string; readonly key: string }["key"]
}

export type SessionInstructionsEntryRemoveOutput = void

export type SessionGenerateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly prompt: { readonly prompt: string }["prompt"]
}

export type SessionGenerateOutput = SessionGenerateResponse["data"]

export type SessionLogInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly after?: { readonly after?: number | undefined; readonly follow?: boolean | undefined }["after"]
  readonly follow?: { readonly after?: number | undefined; readonly follow?: boolean | undefined }["follow"]
}

export type SessionLogOutput = SessionLogItem

export type SessionInterruptInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly resume?: { readonly resume?: boolean | undefined }["resume"]
}

export type SessionInterruptOutput = SessionInterruptResponse

export type SessionRetryInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionRetryOutput = SessionRetryResponse

export type SessionBackgroundInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionBackgroundOutput = void

export type SessionMessageGetInput = {
  readonly sessionID: { readonly sessionID: string; readonly messageID: string }["sessionID"]
  readonly messageID: { readonly sessionID: string; readonly messageID: string }["messageID"]
}

export type SessionMessageGetOutput = { data: SessionMessageInfo }["data"]

export type SessionFormListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type SessionFormListOutput = { data: Array<FormInfo> }["data"]

export type SessionFormCreateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: {
    readonly id?: string | null
    readonly title: string
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly fields: readonly [
      (
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      ),
      ...Array<
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      >,
    ]
  }["id"]
  readonly title: {
    readonly id?: string | null
    readonly title: string
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly fields: readonly [
      (
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      ),
      ...Array<
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      >,
    ]
  }["title"]
  readonly metadata?: {
    readonly id?: string | null
    readonly title: string
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly fields: readonly [
      (
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      ),
      ...Array<
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      >,
    ]
  }["metadata"]
  readonly fields: {
    readonly id?: string | null
    readonly title: string
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly fields: readonly [
      (
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      ),
      ...Array<
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "string"
            readonly format?: "email" | "uri" | "date" | "date-time"
            readonly minLength?: number
            readonly maxLength?: number
            readonly pattern?: string
            readonly placeholder?: string
            readonly default?: string
            readonly options?: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly custom?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "number"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "integer"
            readonly minimum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly maximum?: number | "Infinity" | "-Infinity" | "NaN"
            readonly default?: number | "Infinity" | "-Infinity" | "NaN"
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "boolean"
            readonly default?: boolean
          }
        | {
            readonly key: string
            readonly title?: string
            readonly description?: string
            readonly required?: boolean
            readonly hidden?: boolean
            readonly when?: ReadonlyArray<{
              readonly key: string
              readonly op: "eq" | "neq"
              readonly value: string | number | "Infinity" | "-Infinity" | "NaN" | boolean
            }>
            readonly type: "multiselect"
            readonly options: ReadonlyArray<{
              readonly value: string
              readonly label: string
              readonly description?: string
            }>
            readonly minItems?: number
            readonly maxItems?: number
            readonly custom?: boolean
            readonly default?: ReadonlyArray<string>
          }
        | {
            readonly key: string
            readonly type: "external"
            readonly url: string
            readonly title?: string
            readonly description?: string
          }
      >,
    ]
  }["fields"]
}

export type SessionFormCreateOutput = { data: FormInfo }["data"]

export type SessionFormGetInput = {
  readonly sessionID: { readonly sessionID: string; readonly formID: string }["sessionID"]
  readonly formID: { readonly sessionID: string; readonly formID: string }["formID"]
}

export type SessionFormGetOutput = { data: FormDetail }["data"]

export type SessionFormReplyInput = {
  readonly sessionID: { readonly sessionID: string; readonly formID: string }["sessionID"]
  readonly formID: { readonly sessionID: string; readonly formID: string }["formID"]
  readonly answer: {
    readonly answer: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> }
  }["answer"]
}

export type SessionFormReplyOutput = void

export type SessionFormCancelInput = {
  readonly sessionID: { readonly sessionID: string; readonly formID: string }["sessionID"]
  readonly formID: { readonly sessionID: string; readonly formID: string }["formID"]
}

export type SessionFormCancelOutput = void

export type SessionEnvironmentInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly variables: { readonly variables: { readonly [x: string]: string } }["variables"]
}

export type SessionEnvironmentOutput = void

export type SessionViewInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly idle: { readonly idle: number }["idle"]
}

export type SessionViewOutput = void

export type HarnessCapabilityInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type HarnessCapabilityOutput = HarnessCapabilitiesResponse["data"]

export type HarnessConfigInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type HarnessConfigOutput = HarnessConfigResponse["data"]

export type HarnessCreateInput = {
  readonly provider: {
    readonly provider: "codex" | "claude"
    readonly title?: string | undefined
    readonly location?: { readonly directory: string } | undefined
  }["provider"]
  readonly title?: {
    readonly provider: "codex" | "claude"
    readonly title?: string | undefined
    readonly location?: { readonly directory: string } | undefined
  }["title"]
  readonly location?: {
    readonly provider: "codex" | "claude"
    readonly title?: string | undefined
    readonly location?: { readonly directory: string } | undefined
  }["location"]
}

export type HarnessCreateOutput = HarnessDetailResponse["data"]

export type HarnessDetailInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type HarnessDetailOutput = HarnessDetailResponse["data"]

export type HarnessSnapshotInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type HarnessSnapshotOutput = HarnessSnapshotResponse["data"]

export type HarnessLogInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly after?: { readonly after?: number | undefined; readonly limit?: number | undefined }["after"]
  readonly limit?: { readonly after?: number | undefined; readonly limit?: number | undefined }["limit"]
}

export type HarnessLogOutput = HarnessLogResponse["data"]

export type HarnessRunInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: { readonly id?: string | undefined; readonly text: string }["id"]
  readonly text: { readonly id?: string | undefined; readonly text: string }["text"]
}

export type HarnessRunOutput = HarnessRunResponse["data"]

export type HarnessSteerInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: { readonly id?: string | undefined; readonly text: string }["id"]
  readonly text: { readonly id?: string | undefined; readonly text: string }["text"]
}

export type HarnessSteerOutput = HarnessSteerResponse

export type HarnessInterruptInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type HarnessInterruptOutput = HarnessInterruptResponse

export type HarnessInteractionRespondInput = {
  readonly sessionID: { readonly sessionID: string; readonly interactionID: string }["sessionID"]
  readonly interactionID: { readonly sessionID: string; readonly interactionID: string }["interactionID"]
  readonly outcome: { readonly outcome: "accepted" | "declined"; readonly answer?: string | undefined }["outcome"]
  readonly answer?: { readonly outcome: "accepted" | "declined"; readonly answer?: string | undefined }["answer"]
}

export type HarnessInteractionRespondOutput = HarnessInteractionResponse["data"]

export type HarnessRecoverInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type HarnessRecoverOutput = HarnessDetailResponse["data"]

export type MessageListInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly limit?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly cursor?: string | undefined
    readonly type?:
      | "agent-switched"
      | "model-switched"
      | "location-switched"
      | "user"
      | "synthetic"
      | "system"
      | "skill"
      | "shell"
      | "assistant"
      | "compaction"
      | undefined
  }["limit"]
  readonly order?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly cursor?: string | undefined
    readonly type?:
      | "agent-switched"
      | "model-switched"
      | "location-switched"
      | "user"
      | "synthetic"
      | "system"
      | "skill"
      | "shell"
      | "assistant"
      | "compaction"
      | undefined
  }["order"]
  readonly cursor?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly cursor?: string | undefined
    readonly type?:
      | "agent-switched"
      | "model-switched"
      | "location-switched"
      | "user"
      | "synthetic"
      | "system"
      | "skill"
      | "shell"
      | "assistant"
      | "compaction"
      | undefined
  }["cursor"]
  readonly type?: {
    readonly limit?: number | undefined
    readonly order?: "asc" | "desc" | undefined
    readonly cursor?: string | undefined
    readonly type?:
      | "agent-switched"
      | "model-switched"
      | "location-switched"
      | "user"
      | "synthetic"
      | "system"
      | "skill"
      | "shell"
      | "assistant"
      | "compaction"
      | undefined
  }["type"]
}

export type MessageListOutput = SessionMessagesResponse

export type ModelSafeCatalogInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ModelSafeCatalogOutput = { location: LocationPublicRef; data: ModelCatalog }

export type ModelListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ModelListOutput = { location: LocationPublicRef; data: Array<ModelInfo> }

export type ModelDefaultInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ModelDefaultOutput = { location: LocationPublicRef; data: ModelInfo | null }

export type GenerateTextInput = {
  readonly prompt: {
    readonly prompt: string
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
  }["prompt"]
  readonly model?: {
    readonly prompt: string
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
  }["model"]
}

export type GenerateTextOutput = GenerateTextResponse["data"]

export type ThemeListOutput = ThemeListResponse["data"]

export type ServerMermaidRenderInput = {
  readonly source: { readonly source: string; readonly width: number }["source"]
  readonly width: { readonly source: string; readonly width: number }["width"]
}

export type ServerMermaidRenderOutput = MermaidRenderResponse["data"]

export type ExtensionListOutput = ExtensionListResponse["data"]

export type ExtensionEnabledInput = {
  readonly id: { readonly id: string }["id"]
  readonly enabled: { readonly enabled: boolean }["enabled"]
}

export type ExtensionEnabledOutput = ExtensionResponse["data"]

export type ExtensionGrantInput = {
  readonly id: { readonly id: string }["id"]
  readonly permissions: {
    readonly permissions: ReadonlyArray<"fs.read" | "fs.write" | "network" | "shell" | "session">
  }["permissions"]
}

export type ExtensionGrantOutput = ExtensionGrantResponse["data"]

export type ExtensionRevokeInput = {
  readonly id: { readonly id: string }["id"]
  readonly permissions: {
    readonly permissions: ReadonlyArray<"fs.read" | "fs.write" | "network" | "shell" | "session">
  }["permissions"]
}

export type ExtensionRevokeOutput = ExtensionRevokeResponse["data"]

export type ExtensionUninstallInput = { readonly id: { readonly id: string }["id"] }

export type ExtensionUninstallOutput = ExtensionUninstallResponse["data"]

export type ProviderListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ProviderListOutput = { location: LocationPublicRef; data: Array<ProviderInfo> }

export type ProviderGetInput = {
  readonly providerID: { readonly providerID: string }["providerID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ProviderGetOutput = { location: LocationPublicRef; data: ProviderInfo }

export type ProviderProbeInput = {
  readonly package: {
    readonly package:
      | "@plasma/ai/providers/openai-compatible"
      | "@plasma/ai/providers/openai-compatible-responses"
      | "@plasma/ai/providers/anthropic-compatible"
    readonly baseURL: string
    readonly key?: string
    readonly headers?: { readonly [x: string]: string }
  }["package"]
  readonly baseURL: {
    readonly package:
      | "@plasma/ai/providers/openai-compatible"
      | "@plasma/ai/providers/openai-compatible-responses"
      | "@plasma/ai/providers/anthropic-compatible"
    readonly baseURL: string
    readonly key?: string
    readonly headers?: { readonly [x: string]: string }
  }["baseURL"]
  readonly key?: {
    readonly package:
      | "@plasma/ai/providers/openai-compatible"
      | "@plasma/ai/providers/openai-compatible-responses"
      | "@plasma/ai/providers/anthropic-compatible"
    readonly baseURL: string
    readonly key?: string
    readonly headers?: { readonly [x: string]: string }
  }["key"]
  readonly headers?: {
    readonly package:
      | "@plasma/ai/providers/openai-compatible"
      | "@plasma/ai/providers/openai-compatible-responses"
      | "@plasma/ai/providers/anthropic-compatible"
    readonly baseURL: string
    readonly key?: string
    readonly headers?: { readonly [x: string]: string }
  }["headers"]
}

export type ProviderProbeOutput = ProviderProbeResult

export type IntegrationListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationListOutput = { location: LocationPublicRef; data: Array<IntegrationInfo> }

export type IntegrationGetInput = {
  readonly integrationID: { readonly integrationID: string }["integrationID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationGetOutput = { location: LocationPublicRef; data: IntegrationInfo }

export type IntegrationWellknownAddInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly url: { readonly url: string }["url"]
}

export type IntegrationWellknownAddOutput = void

export type IntegrationConnectKeyInput = {
  readonly integrationID: { readonly integrationID: string }["integrationID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly key: {
    readonly key: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["key"]
  readonly answer?: {
    readonly key: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["answer"]
  readonly label?: {
    readonly key: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["label"]
}

export type IntegrationConnectKeyOutput = void

export type IntegrationOauthConnectInput = {
  readonly integrationID: { readonly integrationID: string }["integrationID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly methodID: {
    readonly methodID: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["methodID"]
  readonly answer?: {
    readonly methodID: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["answer"]
  readonly label?: {
    readonly methodID: string
    readonly answer?: { readonly [x: string]: string | number | boolean | ReadonlyArray<string> } | undefined
    readonly label?: string | undefined
  }["label"]
}

export type IntegrationOauthConnectOutput = { location: LocationPublicRef; data: IntegrationAttempt }

export type IntegrationOauthStatusInput = {
  readonly integrationID: { readonly integrationID: string; readonly attemptID: string }["integrationID"]
  readonly attemptID: { readonly integrationID: string; readonly attemptID: string }["attemptID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationOauthStatusOutput = { location: LocationPublicRef; data: IntegrationAttemptStatus }

export type IntegrationOauthCompleteInput = {
  readonly integrationID: { readonly integrationID: string; readonly attemptID: string }["integrationID"]
  readonly attemptID: { readonly integrationID: string; readonly attemptID: string }["attemptID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly code?: { readonly code?: string | undefined }["code"]
}

export type IntegrationOauthCompleteOutput = void

export type IntegrationOauthCancelInput = {
  readonly integrationID: { readonly integrationID: string; readonly attemptID: string }["integrationID"]
  readonly attemptID: { readonly integrationID: string; readonly attemptID: string }["attemptID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationOauthCancelOutput = void

export type IntegrationCommandConnectInput = {
  readonly integrationID: { readonly integrationID: string }["integrationID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly methodID: { readonly methodID: string; readonly label?: string | undefined }["methodID"]
  readonly label?: { readonly methodID: string; readonly label?: string | undefined }["label"]
}

export type IntegrationCommandConnectOutput = { location: LocationPublicRef; data: IntegrationCommandAttempt }

export type IntegrationCommandStatusInput = {
  readonly integrationID: { readonly integrationID: string; readonly attemptID: string }["integrationID"]
  readonly attemptID: { readonly integrationID: string; readonly attemptID: string }["attemptID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationCommandStatusOutput = { location: LocationPublicRef; data: IntegrationCommandAttemptStatus }

export type IntegrationCommandCancelInput = {
  readonly integrationID: { readonly integrationID: string; readonly attemptID: string }["integrationID"]
  readonly attemptID: { readonly integrationID: string; readonly attemptID: string }["attemptID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type IntegrationCommandCancelOutput = void

export type McpListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type McpListOutput = { location: LocationPublicRef; data: Array<McpServer> }

export type McpAddInput = {
  readonly server: { readonly server: string }["server"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly config: {
    readonly config:
      | {
          readonly type: "local"
          readonly command: ReadonlyArray<string>
          readonly cwd?: string
          readonly environment?: { readonly [x: string]: string }
          readonly disabled?: boolean
          readonly codemode?: boolean
          readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
          readonly protocol?: "legacy" | "auto" | "2026-07-28"
        }
      | {
          readonly type: "remote"
          readonly url: string
          readonly headers?: { readonly [x: string]: string }
          readonly oauth?:
            | {
                readonly client_id?: string
                readonly client_secret?: string
                readonly scope?: string
                readonly callback_port?: number
                readonly redirect_uri?: string
                readonly auth_server_metadata_url?: string
              }
            | false
          readonly disabled?: boolean
          readonly codemode?: boolean
          readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
          readonly protocol?: "legacy" | "auto" | "2026-07-28"
        }
  }["config"]
}

export type McpAddOutput = void

export type McpRemoveInput = {
  readonly server: { readonly server: string }["server"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type McpRemoveOutput = void

export type McpConnectInput = {
  readonly server: { readonly server: string }["server"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type McpConnectOutput = void

export type McpDisconnectInput = {
  readonly server: { readonly server: string }["server"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type McpDisconnectOutput = void

export type McpResourceCatalogInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type McpResourceCatalogOutput = { location: LocationPublicRef; data: McpResourceCatalog }

export type AclpListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type AclpListOutput = { location: LocationPublicRef; data: Array<AclpProvider> }

export type CredentialUpdateInput = {
  readonly credentialID: { readonly credentialID: string }["credentialID"]
  readonly label: { readonly label: string }["label"]
}

export type CredentialUpdateOutput = void

export type CredentialActivateInput = { readonly credentialID: { readonly credentialID: string }["credentialID"] }

export type CredentialActivateOutput = void

export type CredentialRemoveInput = { readonly credentialID: { readonly credentialID: string }["credentialID"] }

export type CredentialRemoveOutput = void

export type ProjectListOutput = Array<Project>

export type ProjectUpdateInput = {
  readonly projectID: { readonly projectID: string }["projectID"]
  readonly canonical?: {
    readonly canonical?: string
    readonly name?: string
    readonly icon?: { readonly url?: string; readonly override?: string; readonly color?: string }
    readonly commands?: { readonly start?: string }
  }["canonical"]
  readonly name?: {
    readonly canonical?: string
    readonly name?: string
    readonly icon?: { readonly url?: string; readonly override?: string; readonly color?: string }
    readonly commands?: { readonly start?: string }
  }["name"]
  readonly icon?: {
    readonly canonical?: string
    readonly name?: string
    readonly icon?: { readonly url?: string; readonly override?: string; readonly color?: string }
    readonly commands?: { readonly start?: string }
  }["icon"]
  readonly commands?: {
    readonly canonical?: string
    readonly name?: string
    readonly icon?: { readonly url?: string; readonly override?: string; readonly color?: string }
    readonly commands?: { readonly start?: string }
  }["commands"]
}

export type ProjectUpdateOutput = Project

export type FormListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type FormListOutput = { location: LocationPublicRef; data: Array<FormInfo> }

export type PermissionRequestListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type PermissionRequestListOutput = { location: LocationPublicRef; data: Array<PermissionRequest> }

export type PermissionSavedListInput = { readonly projectID?: { readonly projectID?: string | undefined }["projectID"] }

export type PermissionSavedListOutput = { data: Array<PermissionSavedInfo> }["data"]

export type PermissionSavedRemoveInput = { readonly id: { readonly id: string }["id"] }

export type PermissionSavedRemoveOutput = void

export type PermissionCreateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly id?: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["id"]
  readonly action: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["action"]
  readonly resources: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["resources"]
  readonly save?: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["save"]
  readonly metadata?: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["metadata"]
  readonly source?: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["source"]
  readonly agent?: {
    readonly id?: string | null
    readonly action: string
    readonly resources: ReadonlyArray<string>
    readonly save?: ReadonlyArray<string>
    readonly metadata?: { readonly [x: string]: JsonValue }
    readonly source?: { readonly type: "tool"; readonly messageID: string; readonly id: string }
    readonly agent?: string | null
  }["agent"]
}

export type PermissionCreateOutput = { data: { id: string; effect: PermissionEffect } }["data"]

export type PermissionListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type PermissionListOutput = { data: Array<PermissionRequest> }["data"]

export type PermissionGetInput = {
  readonly sessionID: { readonly sessionID: string; readonly requestID: string }["sessionID"]
  readonly requestID: { readonly sessionID: string; readonly requestID: string }["requestID"]
}

export type PermissionGetOutput = { data: PermissionRequest }["data"]

export type PermissionReplyInput = {
  readonly sessionID: { readonly sessionID: string; readonly requestID: string }["sessionID"]
  readonly requestID: { readonly sessionID: string; readonly requestID: string }["requestID"]
  readonly decision: {
    readonly decision: "once" | "always" | "reject"
    readonly message?: string | undefined
  }["decision"]
  readonly message?: {
    readonly decision: "once" | "always" | "reject"
    readonly message?: string | undefined
  }["message"]
}

export type PermissionReplyOutput = void

export type FileReadInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly path: string
}

export type FileReadOutput = globalThis.Uint8Array

export type FileListInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path?: string | undefined
  }["location"]
  readonly path?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path?: string | undefined
  }["path"]
}

export type FileListOutput = { location: LocationPublicRef; data: Array<FileSystemEntry> }

export type FileFindInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly query: string
    readonly type?: "file" | "directory" | undefined
    readonly limit?: number | undefined
  }["location"]
  readonly query: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly query: string
    readonly type?: "file" | "directory" | undefined
    readonly limit?: number | undefined
  }["query"]
  readonly type?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly query: string
    readonly type?: "file" | "directory" | undefined
    readonly limit?: number | undefined
  }["type"]
  readonly limit?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly query: string
    readonly type?: "file" | "directory" | undefined
    readonly limit?: number | undefined
  }["limit"]
}

export type FileFindOutput = { location: LocationPublicRef; data: Array<FileSystemEntry> }

export type FileWriteInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path: string
  }["location"]
  readonly path: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path: string
  }["path"]
  readonly payload: globalThis.Uint8Array
}

export type FileWriteOutput = { location: LocationPublicRef; data: FileSystemWrite }

export type LspCapabilitiesInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly file: string
  }["location"]
  readonly file: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly file: string
  }["file"]
}

export type LspCapabilitiesOutput = { location: LocationPublicRef; data: LspCapability }

export type LspQueryInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly op: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["op"]
  readonly file: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["file"]
  readonly line: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["line"]
  readonly character: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["character"]
  readonly revision?: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["revision"]
  readonly text?: {
    readonly op: "definition" | "references" | "symbols"
    readonly file: string
    readonly line: number
    readonly character: number
    readonly revision?: string
    readonly text?: string
  }["text"]
}

export type LspQueryOutput = { location: LocationPublicRef; data: LspResult }

export type WikiListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type WikiListOutput = { location: LocationPublicRef; data: WikiIndex }

export type WikiReadInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path: string
  }["location"]
  readonly path: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly path: string
  }["path"]
}

export type WikiReadOutput = { location: LocationPublicRef; data: WikiContent }

export type CodeviewAckInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly commandID: {
    readonly commandID: string
    readonly outcome: "applied" | "deferred" | "rejected"
    readonly reason?: string
  }["commandID"]
  readonly outcome: {
    readonly commandID: string
    readonly outcome: "applied" | "deferred" | "rejected"
    readonly reason?: string
  }["outcome"]
  readonly reason?: {
    readonly commandID: string
    readonly outcome: "applied" | "deferred" | "rejected"
    readonly reason?: string
  }["reason"]
}

export type CodeviewAckOutput = { location: LocationPublicRef; data: { commandID: string } }

export type CommandListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type CommandListOutput = { location: LocationPublicRef; data: Array<CommandInfo> }

export type SkillListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type SkillListOutput = { location: LocationPublicRef; data: Array<SkillListEntry> }

export type SkillRootsInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type SkillRootsOutput = { location: LocationPublicRef; data: Array<SkillRoot> }

export type WatchListInput = { readonly sessionID?: { readonly sessionID?: string | undefined }["sessionID"] }

export type WatchListOutput = { data: Array<WatchInfo> }["data"]

export type WatchStartInput = {
  readonly sessionID: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["sessionID"]
  readonly command: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["command"]
  readonly cwd?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["cwd"]
  readonly pattern?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["pattern"]
  readonly idleTimeoutMs?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["idleTimeoutMs"]
  readonly maxRuntimeMs?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["maxRuntimeMs"]
  readonly maxInjections?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["maxInjections"]
  readonly workflow?: {
    readonly sessionID: string
    readonly command: string
    readonly cwd?: string
    readonly pattern?: string
    readonly idleTimeoutMs?: number
    readonly maxRuntimeMs?: number
    readonly maxInjections?: number
    readonly workflow?: string
  }["workflow"]
}

export type WatchStartOutput = { data: WatchInfo }["data"]

export type WatchStopInput = { readonly watchID: { readonly watchID: string }["watchID"] }

export type WatchStopOutput = { data: WatchInfo | null }["data"]

export type PresentationGetInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type PresentationGetOutput = { data: PresentationDescriptor }["data"]

export type PresentationActInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly descriptorID: {
    readonly descriptorID: string
    readonly version: number
    readonly revision: number
    readonly actionID: string
    readonly clientKey: string
  }["descriptorID"]
  readonly version: {
    readonly descriptorID: string
    readonly version: number
    readonly revision: number
    readonly actionID: string
    readonly clientKey: string
  }["version"]
  readonly revision: {
    readonly descriptorID: string
    readonly version: number
    readonly revision: number
    readonly actionID: string
    readonly clientKey: string
  }["revision"]
  readonly actionID: {
    readonly descriptorID: string
    readonly version: number
    readonly revision: number
    readonly actionID: string
    readonly clientKey: string
  }["actionID"]
  readonly clientKey: {
    readonly descriptorID: string
    readonly version: number
    readonly revision: number
    readonly actionID: string
    readonly clientKey: string
  }["clientKey"]
}

export type PresentationActOutput = { data: PresentationOutcome }["data"]

export type RpcCallInput = {
  readonly rpcID: { readonly rpcID: string; readonly method: string }["rpcID"]
  readonly method: { readonly rpcID: string; readonly method: string }["method"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly input?: { readonly input: JsonValue }["input"]
}

export type RpcCallOutput = RpcOutput

export type EventSubscribeOutput = V2Event

export type PtyListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type PtyListOutput = { location: LocationPublicRef; data: Array<Pty> }

export type PtyCreateInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly command?: {
    readonly command?: string
    readonly args?: ReadonlyArray<string>
    readonly cwd?: string
    readonly title?: string
    readonly env?: { readonly [x: string]: string }
  }["command"]
  readonly args?: {
    readonly command?: string
    readonly args?: ReadonlyArray<string>
    readonly cwd?: string
    readonly title?: string
    readonly env?: { readonly [x: string]: string }
  }["args"]
  readonly cwd?: {
    readonly command?: string
    readonly args?: ReadonlyArray<string>
    readonly cwd?: string
    readonly title?: string
    readonly env?: { readonly [x: string]: string }
  }["cwd"]
  readonly title?: {
    readonly command?: string
    readonly args?: ReadonlyArray<string>
    readonly cwd?: string
    readonly title?: string
    readonly env?: { readonly [x: string]: string }
  }["title"]
  readonly env?: {
    readonly command?: string
    readonly args?: ReadonlyArray<string>
    readonly cwd?: string
    readonly title?: string
    readonly env?: { readonly [x: string]: string }
  }["env"]
}

export type PtyCreateOutput = { location: LocationPublicRef; data: Pty }

export type PtyGetInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type PtyGetOutput = { location: LocationPublicRef; data: Pty }

export type PtyUpdateInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly title?: {
    readonly title?: string
    readonly size?: { readonly rows: number; readonly cols: number }
  }["title"]
  readonly size?: { readonly title?: string; readonly size?: { readonly rows: number; readonly cols: number } }["size"]
}

export type PtyUpdateOutput = { location: LocationPublicRef; data: Pty }

export type PtyRemoveInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type PtyRemoveOutput = void

export type PtyConnectTokenInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly "x-plasma-ticket"?: { readonly "x-plasma-ticket"?: string | undefined }["x-plasma-ticket"]
}

export type PtyConnectTokenOutput = { location: LocationPublicRef; data: PtyTicketConnectToken }

export type ExperimentalPersistentPtyReadInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly lines?: { readonly lines?: number | undefined }["lines"]
}

export type ExperimentalPersistentPtyReadOutput = { data: PersistentPtyReadResult | null }["data"]

export type ExperimentalPersistentPtyListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type ExperimentalPersistentPtyListOutput = { data: Array<PersistentPtyInfo> }["data"]

export type ExperimentalPersistentPtyCreateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly command?: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["command"]
  readonly args: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["args"]
  readonly cwd?: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["cwd"]
  readonly title: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["title"]
  readonly env: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["env"]
  readonly size?: {
    readonly command?: string
    readonly args: ReadonlyArray<string>
    readonly cwd?: string
    readonly title: string
    readonly env: { readonly [x: string]: string }
    readonly size?: { readonly cols: number; readonly rows: number }
  }["size"]
}

export type ExperimentalPersistentPtyCreateOutput = { data: PersistentPtyInfo }["data"]

export type ExperimentalPersistentPtyShutdownOutput = void

export type ExperimentalPersistentPtyHandoffOutput = { handoff: PersistentPtyHandoff | null }

export type ExperimentalPersistentPtyGetInput = { readonly ptyID: { readonly ptyID: string }["ptyID"] }

export type ExperimentalPersistentPtyGetOutput = { data: PersistentPtyInfo }["data"]

export type ExperimentalPersistentPtyUpdateInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly attachmentID?: {
    readonly attachmentID?: string
    readonly size: { readonly cols: number; readonly rows: number }
  }["attachmentID"]
  readonly size: {
    readonly attachmentID?: string
    readonly size: { readonly cols: number; readonly rows: number }
  }["size"]
}

export type ExperimentalPersistentPtyUpdateOutput = { data: PersistentPtyInfo }["data"]

export type ExperimentalPersistentPtySnapshotInput = { readonly ptyID: { readonly ptyID: string }["ptyID"] }

export type ExperimentalPersistentPtySnapshotOutput = { data: PersistentPtySnapshot }["data"]

export type ExperimentalPersistentPtyRemoveInput = { readonly ptyID: { readonly ptyID: string }["ptyID"] }

export type ExperimentalPersistentPtyRemoveOutput = void

export type ExperimentalPersistentPtyConnectTokenInput = {
  readonly ptyID: { readonly ptyID: string }["ptyID"]
  readonly "x-plasma-ticket"?: { readonly "x-plasma-ticket"?: string | undefined }["x-plasma-ticket"]
}

export type ExperimentalPersistentPtyConnectTokenOutput = { data: PtyTicketConnectToken }["data"]

export type ShellListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ShellListOutput = { location: LocationPublicRef; data: Array<ShellInfo1> }

export type ShellCreateInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly command: {
    readonly command: string
    readonly cwd?: string
    readonly timeout?: number
    readonly metadata?: { readonly [x: string]: JsonValue }
  }["command"]
  readonly cwd?: {
    readonly command: string
    readonly cwd?: string
    readonly timeout?: number
    readonly metadata?: { readonly [x: string]: JsonValue }
  }["cwd"]
  readonly timeout?: {
    readonly command: string
    readonly cwd?: string
    readonly timeout?: number
    readonly metadata?: { readonly [x: string]: JsonValue }
  }["timeout"]
  readonly metadata?: {
    readonly command: string
    readonly cwd?: string
    readonly timeout?: number
    readonly metadata?: { readonly [x: string]: JsonValue }
  }["metadata"]
}

export type ShellCreateOutput = { location: LocationPublicRef; data: ShellInfo1 }

export type ShellGetInput = {
  readonly id: { readonly id: string }["id"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ShellGetOutput = { location: LocationPublicRef; data: ShellInfo1 }

export type ShellOutputInput = {
  readonly id: { readonly id: string }["id"]
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly cursor?: number | undefined
    readonly limit?: number | undefined
  }["location"]
  readonly cursor?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly cursor?: number | undefined
    readonly limit?: number | undefined
  }["cursor"]
  readonly limit?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly cursor?: number | undefined
    readonly limit?: number | undefined
  }["limit"]
}

export type ShellOutputOutput = {
  location: LocationPublicRef
  data: { output: string; cursor: number; size: number; truncated: boolean }
}

export type ShellRemoveInput = {
  readonly id: { readonly id: string }["id"]
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ShellRemoveOutput = void

export type ReferenceListInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ReferenceListOutput = { location: LocationPublicRef; data: Array<ReferenceInfo> }

export type WorktreeListInput = { readonly projectID: { readonly projectID: string }["projectID"] }

export type WorktreeListOutput = WorktreeList

export type WorktreeCreateInput = {
  readonly projectID: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["projectID"]
  readonly from?: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["from"]
  readonly branch?: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["branch"]
  readonly directory?: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["directory"]
  readonly name?: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["name"]
  readonly setup?: {
    readonly projectID: string
    readonly from?: string
    readonly branch?: string
    readonly directory?: string
    readonly name?: string
    readonly setup?: boolean
  }["setup"]
}

export type WorktreeCreateOutput = WorktreeInfo

export type WorktreeRemoveInput = {
  readonly projectID: { readonly projectID: string; readonly directory: string; readonly force: boolean }["projectID"]
  readonly directory: { readonly projectID: string; readonly directory: string; readonly force: boolean }["directory"]
  readonly force: { readonly projectID: string; readonly directory: string; readonly force: boolean }["force"]
}

export type WorktreeRemoveOutput = void

export type WorktreeRefreshInput = { readonly projectID: { readonly projectID: string }["projectID"] }

export type WorktreeRefreshOutput = void

export type RepoSetListOutput = Array<RepoSetInfo>

export type RepoSetCreateInput = {
  readonly name: {
    readonly name: string
    readonly members: ReadonlyArray<{ readonly projectID: string; readonly branch?: string }>
  }["name"]
  readonly members: {
    readonly name: string
    readonly members: ReadonlyArray<{ readonly projectID: string; readonly branch?: string }>
  }["members"]
}

export type RepoSetCreateOutput = RepoSetInfo

export type RepoSetRemoveInput = { readonly setID: { readonly setID: string }["setID"] }

export type RepoSetRemoveOutput = void

export type RepoSetStartInput = {
  readonly setID: { readonly setID: string; readonly name?: string; readonly setup?: boolean }["setID"]
  readonly name?: { readonly setID: string; readonly name?: string; readonly setup?: boolean }["name"]
  readonly setup?: { readonly setID: string; readonly name?: string; readonly setup?: boolean }["setup"]
}

export type RepoSetStartOutput = RepoSetTask

export type RepoSetTaskListOutput = Array<RepoSetTask>

export type RepoSetTaskRemoveInput = { readonly taskID: { readonly taskID: string }["taskID"] }

export type RepoSetTaskRemoveOutput = void

export type VcsGetInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type VcsGetOutput = { location: LocationPublicRef; data: VcsInfo }

export type VcsBaseInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type VcsBaseOutput = { location: LocationPublicRef; data: VcsBase | null }

export type VcsStatusInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type VcsStatusOutput = { location: LocationPublicRef; data: Array<VcsFileStatus> }

export type VcsBranchListInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly search?: string | undefined
    readonly limit?: number | undefined
  }["location"]
  readonly search?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly search?: string | undefined
    readonly limit?: number | undefined
  }["search"]
  readonly limit?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly search?: string | undefined
    readonly limit?: number | undefined
  }["limit"]
}

export type VcsBranchListOutput = { location: LocationPublicRef; data: VcsBranchList }

export type VcsDiffInput = {
  readonly location?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly mode: "working" | "branch" | "committed"
    readonly base?: string | undefined
    readonly context?: number | undefined
  }["location"]
  readonly mode: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly mode: "working" | "branch" | "committed"
    readonly base?: string | undefined
    readonly context?: number | undefined
  }["mode"]
  readonly base?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly mode: "working" | "branch" | "committed"
    readonly base?: string | undefined
    readonly context?: number | undefined
  }["base"]
  readonly context?: {
    readonly location?: { readonly directory?: string | undefined } | undefined
    readonly mode: "working" | "branch" | "committed"
    readonly base?: string | undefined
    readonly context?: number | undefined
  }["context"]
}

export type VcsDiffOutput = { location: LocationPublicRef; data: Array<FileDiffInfo> }

export type DebugLocationListOutput = Array<LocationPublicRef>

export type DebugLocationEvictInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type DebugLocationEvictOutput = void

export type MigrationV1StatusOutput =
  | { status: "required" | "completed" }
  | { status: "running"; progress: { label: string; numerator?: number | undefined; denominator?: number | undefined } }
  | { status: "error"; error: string }

export type WebsearchProvidersInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type WebsearchProvidersOutput = { location: LocationPublicRef; data: Array<WebSearchProvider> }

export type WebsearchQueryInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly query: { readonly query: string; readonly providerID?: string }["query"]
  readonly providerID?: { readonly query: string; readonly providerID?: string }["providerID"]
}

export type WebsearchQueryOutput = {
  location: LocationPublicRef
  data: { providerID: string; results: Array<WebSearchResult> }
}

export type ReportEnduranceInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
  readonly confirm: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["confirm"]
  readonly server: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["server"]
  readonly board: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["board"]
  readonly key: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["key"]
  readonly title: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["title"]
  readonly expected: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["expected"]
  readonly actual: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["actual"]
  readonly steps: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["steps"]
  readonly evidence: {
    readonly confirm: true
    readonly server: string
    readonly board: string
    readonly key: string
    readonly title: string
    readonly expected: string
    readonly actual: string
    readonly steps: string
    readonly evidence: string
  }["evidence"]
}

export type ReportEnduranceOutput = { location: LocationPublicRef; data: { ref: string; title: string } }

export type ConfigSafeSettingsInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ConfigSafeSettingsOutput = ConfigSettingsSummary

export type ConfigUpdateSafeSettingsInput = {
  readonly model?: {
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly model_tiers?: {
      readonly fast?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly standard?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly strong?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      }
    }
    readonly aclp?: {
      readonly providers: {
        readonly [x: string]: {
          readonly command?: ReadonlyArray<string>
          readonly enabled?: boolean
          readonly required?: boolean
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
        } | null
      }
    }
  }["model"]
  readonly model_tiers?: {
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly model_tiers?: {
      readonly fast?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly standard?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly strong?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      }
    }
    readonly aclp?: {
      readonly providers: {
        readonly [x: string]: {
          readonly command?: ReadonlyArray<string>
          readonly enabled?: boolean
          readonly required?: boolean
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
        } | null
      }
    }
  }["model_tiers"]
  readonly agents?: {
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly model_tiers?: {
      readonly fast?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly standard?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly strong?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      }
    }
    readonly aclp?: {
      readonly providers: {
        readonly [x: string]: {
          readonly command?: ReadonlyArray<string>
          readonly enabled?: boolean
          readonly required?: boolean
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
        } | null
      }
    }
  }["agents"]
  readonly aclp?: {
    readonly model?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    readonly model_tiers?: {
      readonly fast?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly standard?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      readonly strong?: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model: { readonly id: string; readonly providerID: string; readonly variant?: string } | null
      }
    }
    readonly aclp?: {
      readonly providers: {
        readonly [x: string]: {
          readonly command?: ReadonlyArray<string>
          readonly enabled?: boolean
          readonly required?: boolean
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
        } | null
      }
    }
  }["aclp"]
}

export type ConfigUpdateSafeSettingsOutput = void

export type ConfigGetInput = {
  readonly location?: { readonly location?: { readonly directory?: string | undefined } | undefined }["location"]
}

export type ConfigGetOutput = Array<ConfigPublicEntry>

export type ConfigShellsOutput = Array<ConfigShellOption>

export type ConfigUpdateInput = {
  readonly shell?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["shell"]
  readonly model?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["model"]
  readonly model_tiers?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["model_tiers"]
  readonly compat?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["compat"]
  readonly goal?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["goal"]
  readonly compaction?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["compaction"]
  readonly experimental?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["experimental"]
  readonly workflow?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["workflow"]
  readonly hooks?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["hooks"]
  readonly mcp?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["mcp"]
  readonly aclp?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["aclp"]
  readonly providers?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["providers"]
  readonly agents?: {
    readonly shell?: string | null
    readonly model?: string | null
    readonly model_tiers?: {
      readonly fast?: string | null
      readonly standard?: string | null
      readonly strong?: string | null
    }
    readonly compat?: { readonly claude?: { readonly skills?: boolean | null; readonly mcp?: boolean | null } }
    readonly goal?: { readonly auto_continue?: boolean | null; readonly auto_complete?: boolean | null }
    readonly compaction?: {
      readonly auto?: boolean | null
      readonly keep?: { readonly tokens?: number | null }
      readonly buffer?: number | null
    }
    readonly experimental?: { readonly subagent_depth?: number | null; readonly subagent_timeout?: number | null }
    readonly workflow?: {
      readonly verify?: ReadonlyArray<string> | null
      readonly max_parallel?: number | null
      readonly max_tasks?: number | null
    }
    readonly hooks?: {
      readonly WorkflowStart?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly WorkflowStop?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCreated?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskStarted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskCompleted?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly TaskFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterTool?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly ToolFailed?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterModel?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly BeforeCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AfterCompact?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
      readonly AgentIdle?: ReadonlyArray<{
        readonly command: string
        readonly matcher?: string
        readonly timeout?: number
      }> | null
    }
    readonly mcp?: {
      readonly servers?: {
        readonly [x: string]:
          | {
              readonly type: "local"
              readonly command: ReadonlyArray<string>
              readonly cwd?: string
              readonly environment?: { readonly [x: string]: string }
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | {
              readonly type: "remote"
              readonly url: string
              readonly headers?: { readonly [x: string]: string }
              readonly oauth?:
                | {
                    readonly client_id?: string
                    readonly client_secret?: string
                    readonly scope?: string
                    readonly callback_port?: number
                    readonly redirect_uri?: string
                    readonly auth_server_metadata_url?: string
                  }
                | false
              readonly disabled?: boolean
              readonly codemode?: boolean
              readonly timeout?: { readonly startup?: number; readonly catalog?: number; readonly execution?: number }
              readonly protocol?: "legacy" | "auto" | "2026-07-28"
            }
          | null
      }
    }
    readonly aclp?: {
      readonly providers?: {
        readonly [x: string]: {
          readonly command: ReadonlyArray<string>
          readonly env?: { readonly [x: string]: string }
          readonly input_fields?: ReadonlyArray<
            | "current_task"
            | "message_text"
            | "tool_name"
            | "tool_arguments"
            | "tool_result"
            | "tool_call_ids"
            | "compaction_summary"
          >
          readonly events?: ReadonlyArray<
            | "session.started"
            | "message.received"
            | "tool.started"
            | "tool.completed"
            | "context.compacted"
            | "session.ended"
          >
          readonly max_tokens?: number
          readonly max_items?: number
          readonly timeout_ms?: number
          readonly required?: boolean
          readonly enabled?: boolean
        } | null
      }
    }
    readonly providers?: {
      readonly [x: string]: {
        readonly canonical?: string
        readonly name?: string
        readonly env?: ReadonlyArray<string>
        readonly package?: string
        readonly settings?: {
          readonly timeout?: number | false
          readonly chunkTimeout?: number
          readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
          readonly transport?: "http" | "websocket"
          readonly discover?: boolean
        } & { readonly [x: string]: JsonValue | undefined }
        readonly headers?: { readonly [x: string]: string }
        readonly body?: { readonly [x: string]: JsonValue }
        readonly models?: {
          readonly [x: string]: {
            readonly modelID?: string
            readonly family?: string
            readonly name?: string
            readonly compatibility?: {
              readonly reasoningField?: "reasoning" | "reasoning_content" | "reasoning_text" | (string & {})
              readonly requireReasoning?: boolean
              readonly maxTokensField?: "max_completion_tokens" | "max_tokens"
              readonly requireFinishReason?: boolean
              readonly requireAssistantAfterTool?: boolean
              readonly supportsPromptCacheKey?: boolean
            }
            readonly package?: string
            readonly settings?: { readonly compaction?: { readonly type: "summary" } | { readonly type: "native" } } & {
              readonly [x: string]: JsonValue | undefined
            }
            readonly headers?: { readonly [x: string]: string }
            readonly body?: { readonly [x: string]: JsonValue }
            readonly capabilities?: {
              readonly tools?: boolean
              readonly input?: ReadonlyArray<string>
              readonly output?: ReadonlyArray<string>
            }
            readonly variants?: ReadonlyArray<{
              readonly id: string
              readonly settings?: {
                readonly compaction?: { readonly type: "summary" } | { readonly type: "native" }
              } & { readonly [x: string]: JsonValue | undefined }
              readonly headers?: { readonly [x: string]: string }
              readonly body?: { readonly [x: string]: JsonValue }
            }>
            readonly cost?:
              | {
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }
              | ReadonlyArray<{
                  readonly tier?: { readonly type: "context"; readonly size: number }
                  readonly input: number
                  readonly output: number
                  readonly cache?: { readonly read?: number; readonly write?: number }
                }>
            readonly disabled?: boolean
            readonly limit?: { readonly context?: number; readonly input?: number; readonly output?: number }
          }
        }
      } | null
    }
    readonly agents?: {
      readonly [x: string]: {
        readonly model?:
          | string
          | { readonly providerID: string; readonly model: string; readonly variant?: string }
          | null
      } | null
    }
  }["agents"]
}

export type ConfigUpdateOutput = void

export type ConfigGlobalOutput = { [x: string]: JsonValue }

export type TaskListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type TaskListOutput = { data: Array<TaskInfo> }["data"]

export type TaskGetInput = { readonly taskID: { readonly taskID: string }["taskID"] }

export type TaskGetOutput = TaskInfo

export type TaskCancelInput = { readonly taskID: { readonly taskID: string }["taskID"] }

export type TaskCancelOutput = TaskInfo

export type TaskRestartInput = { readonly taskID: { readonly taskID: string }["taskID"] }

export type TaskRestartOutput = TaskInfo

export type MailboxListInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly unread?: { readonly unread?: "true" | "false" | undefined }["unread"]
}

export type MailboxListOutput = { data: Array<MailboxInfo1> }["data"]

export type MailboxTreeInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type MailboxTreeOutput = { data: Array<MailboxInfo1>; names: { [x: string]: string } }

export type MailboxSendInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly text: {
    readonly text: string
    readonly kind?: "message" | "request" | "result" | "event" | undefined
    readonly replyTo?: string | undefined
  }["text"]
  readonly kind?: {
    readonly text: string
    readonly kind?: "message" | "request" | "result" | "event" | undefined
    readonly replyTo?: string | undefined
  }["kind"]
  readonly replyTo?: {
    readonly text: string
    readonly kind?: "message" | "request" | "result" | "event" | undefined
    readonly replyTo?: string | undefined
  }["replyTo"]
}

export type MailboxSendOutput = MailboxInfo1

export type ChannelListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type ChannelListOutput = { data: Array<ChannelSummary> }["data"]

export type ChannelCreateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly name: {
    readonly name: string
    readonly topic?: string | undefined
    readonly members?: ReadonlyArray<string> | undefined
  }["name"]
  readonly topic?: {
    readonly name: string
    readonly topic?: string | undefined
    readonly members?: ReadonlyArray<string> | undefined
  }["topic"]
  readonly members?: {
    readonly name: string
    readonly topic?: string | undefined
    readonly members?: ReadonlyArray<string> | undefined
  }["members"]
}

export type ChannelCreateOutput = ChannelInfo

export type ChannelReadInput = {
  readonly sessionID: { readonly sessionID: string; readonly channelID: string }["sessionID"]
  readonly channelID: { readonly sessionID: string; readonly channelID: string }["channelID"]
  readonly since?: {
    readonly since?: number | undefined
    readonly last?: number | undefined
    readonly thread?: string | undefined
  }["since"]
  readonly last?: {
    readonly since?: number | undefined
    readonly last?: number | undefined
    readonly thread?: string | undefined
  }["last"]
  readonly thread?: {
    readonly since?: number | undefined
    readonly last?: number | undefined
    readonly thread?: string | undefined
  }["thread"]
}

export type ChannelReadOutput = { data: Array<ChannelPost> }["data"]

export type ChannelPostInput = {
  readonly sessionID: { readonly sessionID: string; readonly channelID: string }["sessionID"]
  readonly channelID: { readonly sessionID: string; readonly channelID: string }["channelID"]
  readonly id?: { readonly id?: string | undefined; readonly text: string; readonly replyTo?: string | undefined }["id"]
  readonly text: {
    readonly id?: string | undefined
    readonly text: string
    readonly replyTo?: string | undefined
  }["text"]
  readonly replyTo?: {
    readonly id?: string | undefined
    readonly text: string
    readonly replyTo?: string | undefined
  }["replyTo"]
}

export type ChannelPostOutput = { post: ChannelPost; pushed: number }

export type ChannelMembersInput = {
  readonly sessionID: { readonly sessionID: string; readonly channelID: string }["sessionID"]
  readonly channelID: { readonly sessionID: string; readonly channelID: string }["channelID"]
}

export type ChannelMembersOutput = { data: Array<string> }["data"]

export type ChannelDeleteInput = {
  readonly sessionID: { readonly sessionID: string; readonly channelID: string }["sessionID"]
  readonly channelID: { readonly sessionID: string; readonly channelID: string }["channelID"]
}

export type ChannelDeleteOutput = void

export type BrowserStatusOutput = BrowserStatus

export type BrowserPageListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type BrowserPageListOutput = { data: Array<BrowserPage> }["data"]

export type BrowserNavigateInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly url: { readonly url: string; readonly tabId?: number }["url"]
  readonly tabId?: { readonly url: string; readonly tabId?: number }["tabId"]
}

export type BrowserNavigateOutput = BrowserNavigated

export type BrowserScreenshotInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly tabId?: { readonly tabId?: number }["tabId"]
}

export type BrowserScreenshotOutput = BrowserScreenshot

export type WorkflowDefinitionListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type WorkflowDefinitionListOutput = { data: Array<WorkflowDefinition> }["data"]

export type WorkflowDefinitionSourceInput = {
  readonly sessionID: { readonly sessionID: string; readonly workflow: string }["sessionID"]
  readonly workflow: { readonly sessionID: string; readonly workflow: string }["workflow"]
}

export type WorkflowDefinitionSourceOutput = { script: string; digest: string }

export type WorkflowListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type WorkflowListOutput = { data: Array<WorkflowRun1> }["data"]

export type WorkflowRecentInput = {
  readonly sessionID?: { readonly sessionID?: string | undefined; readonly limit?: number | undefined }["sessionID"]
  readonly limit?: { readonly sessionID?: string | undefined; readonly limit?: number | undefined }["limit"]
}

export type WorkflowRecentOutput = { data: Array<WorkflowRun1> }["data"]

export type WorkflowStartInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly workflow: {
    readonly workflow: string
    readonly input?: string | undefined
    readonly script?: string | undefined
    readonly path?: string | undefined
    readonly digest?: string | undefined
  }["workflow"]
  readonly input?: {
    readonly workflow: string
    readonly input?: string | undefined
    readonly script?: string | undefined
    readonly path?: string | undefined
    readonly digest?: string | undefined
  }["input"]
  readonly script?: {
    readonly workflow: string
    readonly input?: string | undefined
    readonly script?: string | undefined
    readonly path?: string | undefined
    readonly digest?: string | undefined
  }["script"]
  readonly path?: {
    readonly workflow: string
    readonly input?: string | undefined
    readonly script?: string | undefined
    readonly path?: string | undefined
    readonly digest?: string | undefined
  }["path"]
  readonly digest?: {
    readonly workflow: string
    readonly input?: string | undefined
    readonly script?: string | undefined
    readonly path?: string | undefined
    readonly digest?: string | undefined
  }["digest"]
}

export type WorkflowStartOutput = WorkflowRun1

export type WorkflowDesignListInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type WorkflowDesignListOutput = { data: Array<WorkflowDesign> }["data"]

export type WorkflowDesignSaveInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly design: {
    readonly design: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    }
    readonly scope?: "project" | "global" | null
    readonly expectedRevision?: number | null
  }["design"]
  readonly scope?: {
    readonly design: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    }
    readonly scope?: "project" | "global" | null
    readonly expectedRevision?: number | null
  }["scope"]
  readonly expectedRevision?: {
    readonly design: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    }
    readonly scope?: "project" | "global" | null
    readonly expectedRevision?: number | null
  }["expectedRevision"]
}

export type WorkflowDesignSaveOutput = WorkflowDesign

export type WorkflowDesignReviseInput = {
  readonly sessionID: { readonly sessionID: string }["sessionID"]
  readonly instruction: {
    readonly instruction: string
    readonly design?: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    } | null
    readonly name?: string | null
  }["instruction"]
  readonly design?: {
    readonly instruction: string
    readonly design?: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    } | null
    readonly name?: string | null
  }["design"]
  readonly name?: {
    readonly instruction: string
    readonly design?: {
      readonly name: string
      readonly description?: string
      readonly revision: number
      readonly roles: ReadonlyArray<{
        readonly id: string
        readonly name: string
        readonly agent?: string
        readonly description?: string
      }>
      readonly tasks: ReadonlyArray<{
        readonly id: string
        readonly title: string
        readonly prompt: string
        readonly role: string
        readonly dependsOn: ReadonlyArray<string>
        readonly gate?: {
          readonly kind: "review" | "test" | "approval"
          readonly commands?: ReadonlyArray<string>
          readonly repair?: { readonly task: string; readonly max: number }
        }
      }>
      readonly source?: "builtin" | "project" | "global" | "dynamic"
    } | null
    readonly name?: string | null
  }["name"]
}

export type WorkflowDesignReviseOutput = WorkflowDesign

export type WorkflowInterruptInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type WorkflowInterruptOutput = { data: Array<WorkflowRun1> }["data"]

export type WorkflowGetInput = { readonly runID: { readonly runID: string }["runID"] }

export type WorkflowGetOutput = WorkflowDetail

export type WorkflowPauseInput = { readonly runID: { readonly runID: string }["runID"] }

export type WorkflowPauseOutput = WorkflowRun1

export type WorkflowResumeInput = { readonly runID: { readonly runID: string }["runID"] }

export type WorkflowResumeOutput = WorkflowRun1

export type WorkflowRetryInput = { readonly runID: { readonly runID: string }["runID"] }

export type WorkflowRetryOutput = WorkflowRun1

export type WorkflowCancelInput = { readonly runID: { readonly runID: string }["runID"] }

export type WorkflowCancelOutput = WorkflowRun1

export type WorkflowSkipInput = {
  readonly runID: { readonly runID: string; readonly stepID: string }["runID"]
  readonly stepID: { readonly runID: string; readonly stepID: string }["stepID"]
}

export type WorkflowSkipOutput = WorkflowStep1

export type WorkflowSaveInput = {
  readonly runID: { readonly runID: string }["runID"]
  readonly name?: {
    readonly name?: string | undefined
    readonly scope?: "project" | "global" | undefined
    readonly overwrite?: boolean | undefined
  }["name"]
  readonly scope?: {
    readonly name?: string | undefined
    readonly scope?: "project" | "global" | undefined
    readonly overwrite?: boolean | undefined
  }["scope"]
  readonly overwrite?: {
    readonly name?: string | undefined
    readonly scope?: "project" | "global" | undefined
    readonly overwrite?: boolean | undefined
  }["overwrite"]
}

export type WorkflowSaveOutput = WorkflowDefinition

export type TeamGetInput = { readonly sessionID: { readonly sessionID: string }["sessionID"] }

export type TeamGetOutput = { data: TeamInfo | null }["data"]
