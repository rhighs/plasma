import { render, useRenderer, useTerminalDimensions } from "@opentui/solid"
import { Effect, Latch } from "effect"
import { Service, type Endpoint } from "@supercode/client/effect/service"
import {
  Supercode,
  type HarnessCapabilitySnapshot,
  type HarnessProvider,
  type LocationRef,
  type SessionInfo,
} from "@supercode/client"
import { Global } from "@supercode/util/global"
import { ClipboardProvider, copyNotice, useClipboard } from "./context/clipboard"
import { LogProvider, useLog, type LogSink } from "./context/log"
import { ExitProvider, useExit } from "./context/exit"
import { EpilogueProvider } from "./context/epilogue"
import { Selection } from "./util/selection"
import { boundHighlighting } from "./util/highlight"
import {
  CliRenderEvents,
  createCliRenderer,
  getTreeSitterClient,
  MouseButton,
  type CliRenderer,
  type CliRendererConfig,
  type ThemeMode,
} from "@opentui/core"
import { RouteProvider, useRoute } from "./context/route"
import {
  Switch,
  Match,
  createEffect,
  createMemo,
  ErrorBoundary,
  createSignal,
  onMount,
  onCleanup,
  batch,
  Show,
  type ParentProps,
} from "solid-js"
import {
  TuiLifecycleProvider,
  TuiAppProvider,
  TuiPathsProvider,
  TuiStartupProvider,
  TuiTerminalEnvironmentProvider,
  useTuiApp,
  useTuiStartup,
  useTuiTerminalEnvironment,
  type TuiApp,
} from "./context/runtime"
import { DialogProvider, DialogSheet, useDialog } from "./ui/dialog"
import { DialogIntegration } from "./component/dialog-integration"
import { ErrorComponent } from "./component/error-component"
import { PluginRouteMissing } from "./component/plugin-route-missing"
import { EditorContextProvider } from "./context/editor"
import { useEvent } from "./context/event"
import { ClientProvider, useClient } from "./context/client"
import { StartupLoading } from "./component/startup-loading"
import { DevToolsBar } from "./component/devtools-bar"
import { Reconnecting } from "./component/reconnecting"
import { MigrationOverlay } from "./component/migration-overlay"
import { DataProvider, useData } from "./context/data"
import { SessionTabsProvider, useSessionTabs } from "./context/session-tabs"
import { LocationProvider, useLocation } from "./context/location"
import { LocalProvider, useLocal } from "./context/local"
import { PermissionProvider } from "./context/permission"
import { DialogModel } from "./component/dialog-model"
import { useConnected } from "./component/use-connected"
import { DialogMcp } from "./component/dialog-mcp"
import { DialogStatus } from "./component/dialog-status"
import { openSettings, SettingsPage } from "./component/settings/page"
import { DialogDebug } from "./component/dialog-debug"
import { DialogThemeList } from "./component/dialog-theme-list"
import { DialogHelp } from "./ui/dialog-help"
import { DialogAgent } from "./component/dialog-agent"
import { DialogSessionList } from "./component/dialog-session-list"
import { DialogOpen, DialogOpenKey, moveOpenSession } from "./component/dialog-open"
import { clampSidebarWidth, SIDEBAR_MIN_WIDTH, SIDEBAR_WIDTH, SessionTree } from "./component/session-tree"
import { ThemeErrorToast } from "./component/theme-error-toast"
import { TmuxEscapeToast } from "./component/tmux-escape-toast"
import { createThemeSource, ThemeProvider, useTheme } from "./context/theme"
import { Home } from "./routes/home"
import { PromptHistoryProvider } from "./prompt/history"
import { FrecencyProvider } from "./prompt/frecency"
import { PromptStashProvider } from "./prompt/stash"
import { Toast, ToastProvider, useToast } from "./ui/toast"
import { isFallbackTitle } from "@supercode/util/session-title-fallback"
import { hasQueuedPrompt } from "./util/session"
import { parse } from "./util/model"
import { ArgsProvider, useArgs, type Args } from "./context/args"
import { PromptRefProvider, usePromptRef } from "./context/prompt"
import { Config, ConfigProvider, useConfig } from "./config"
import { newSessionLocation } from "./config/new-session-location"
import { PluginProvider, usePlugin, type PackageSource } from "./plugin/context"
import { localPluginDirectories } from "./plugin/discovery"
import { PluginRoute, Slot } from "./plugin/render"
import { PaneResizeHandle } from "./ui/pane-resize-handle"
import { createPaneResize } from "./ui/pane-resize"
import { CommandPaletteDialog } from "./component/command-palette"
import { COMMAND_PALETTE_COMMAND, Keymap, type KeymapCommand } from "./context/keymap"

import { DialogEffort } from "./component/dialog-effort"
import { applyKittyKeyboard, destroyRenderer, kittyKeyboardOptions } from "./util/renderer"
import { cliErrorMessage, errorFormat, errorMessage } from "./util/error"
import { AttentionProvider } from "./context/attention"
import { StorageProvider, useStorage } from "./context/storage"
import { SessionTerminalsProvider } from "./context/session-terminals"
import { PanelProvider, usePanel } from "./context/panel"
import { SessionFrame } from "./component/session-frame"
import { createTuiClipboard } from "./clipboard"
import { canCreateHarness, createHarnessSession, harnessCreateLocation } from "./routes/session/harness-create"

const appGlobalBindingCommands = ["session.list", "session.new", "open.menu"] as const
const startupRequestTimeout = 10_000

const sessionTabBindingCommands = [
  "session.tab.next",
  "session.tab.previous",
  "session.tab.next_unread",
  "session.tab.previous_unread",
  "session.tab.close",
  "session.tab.reopen",
  "session.tab.select.1",
  "session.tab.select.2",
  "session.tab.select.3",
  "session.tab.select.4",
  "session.tab.select.5",
  "session.tab.select.6",
  "session.tab.select.7",
  "session.tab.select.8",
  "session.tab.select.9",
  "session.tab.select.10",
] as const

const pinnedSessionBindingCommands = [
  "session.quick_switch.1",
  "session.quick_switch.2",
  "session.quick_switch.3",
  "session.quick_switch.4",
  "session.quick_switch.5",
  "session.quick_switch.6",
  "session.quick_switch.7",
  "session.quick_switch.8",
  "session.quick_switch.9",
] as const

const appBindingCommands = [
  "command.palette.show",
  "model.list",
  "model.cycle_recent",
  "model.cycle_recent_reverse",
  "model.cycle_favorite",
  "model.cycle_favorite_reverse",
  "agent.list",
  "mcp.list",
  "agent.cycle",
  "agent.cycle.reverse",
  "variant.cycle",
  "variant.list",
  "provider.connect",
  "supercode.settings",
  "supercode.status",
  "service.restart",
  "location.reload",
  "supercode.debug",
  "theme.switch",
  "help.show",
  "diff.open",
  "app.debug",
  "app.console",
  "terminal.suspend",
  "terminal.title.toggle",
  "app.toggle.animations",
  "app.toggle.file_context",
  "app.toggle.diffwrap",
  "app.toggle.paste_summary",
] as const

export type TuiInput = {
  app: TuiApp
  server: {
    endpoint: Endpoint
    service?: {
      reconnect: (signal: AbortSignal) => Promise<Endpoint>
      restart: () => Promise<void>
    }
  }
  args: Args
  config: Config.Interface
  packages: PackageSource
  environment?: Readonly<Record<string, string>>
  reload?: {
    signal: AbortSignal
    initialState?: TuiReloadState
    startup: TuiReloadStartup
    reportState: (state: TuiReloadState) => void
  }
  terminalHandoff?: () => Promise<
    | {
        readonly renderer: CliRenderer
        readonly mode: ThemeMode | null
        readonly complete: () => void
      }
    | undefined
  >
  log?: LogSink
}

export type TuiReloadIntent =
  | { readonly type: "home"; readonly location: LocationRef }
  | { readonly type: "session"; readonly sessionID: string }

export type TuiReloadStartup = {
  readonly routeConsumed: boolean
  readonly promptConsumed: boolean
  readonly promptID?: string
}

export type TuiReloadState = {
  readonly intent: TuiReloadIntent
  readonly startup: TuiReloadStartup
}

export function restoredSessionRoute(state: TuiReloadState | undefined, prompt: string | undefined) {
  if (state?.intent.type !== "session" || prompt === undefined) return
  return {
    type: "session" as const,
    sessionID: state.intent.sessionID,
    prompt: { text: prompt, files: [], agents: [], pasted: [] },
  }
}

export const run = Effect.fn("Tui.run")(function* (input: TuiInput) {
  const log = input.log ?? (() => {})
  const global = yield* Global.Service
  const config = Config.resolve(yield* Effect.tryPromise(() => input.config.get()), {
    terminalSuspend: process.platform !== "win32",
  })
  const options = { baseUrl: input.server.endpoint.url, headers: Service.headers(input.server.endpoint) }
  const api = Supercode.make(options)
  // Nothing is on screen yet, so a server that accepts the connection but never answers must fail
  // startup with a reason instead of leaving the terminal blank.
  const startup = { signal: AbortSignal.timeout(startupRequestTimeout) }
  const location = yield* Effect.tryPromise(() =>
    api.file.list({ location: { directory: process.cwd() } }, startup),
  ).pipe(
    Effect.map((response) => response.location),
    Effect.catch(() =>
      Effect.tryPromise({
        try: () => api.location.get(undefined, startup),
        catch: (cause) =>
          new Error(
            `The server at ${input.server.endpoint.url} did not return the working directory (${cause instanceof Error ? cause.message : String(cause)})`,
            { cause },
          ),
      }),
    ),
  )
  const directory = location.directory
  const pluginDirectories = yield* Effect.promise(() => localPluginDirectories(process.cwd(), global.config))
  const handoff = input.terminalHandoff ? yield* Effect.promise(input.terminalHandoff) : undefined
  const managed = input.server.service
  const service = managed
    ? {
        reconnect: async (signal: AbortSignal) => {
          const endpoint = await managed.reconnect(signal)
          const next = { baseUrl: endpoint.url, headers: Service.headers(endpoint) }
          return { api: Supercode.make(next), url: endpoint.url }
        },
        restart: managed.restart,
      }
    : undefined
  const exit = { epilogue: undefined as string | undefined, reason: undefined as unknown }
  const result = yield* Effect.scoped(
    Effect.gen(function* () {
      const options = {
        externalOutputMode: "passthrough",
        // Continuous ("live") animations such as the running tab pulse repaint the whole tree
        // every frame. Input-driven renders still use maxFps (60).
        targetFps: 30,
        gatherStats: false,
        exitOnCtrlC: false,
        useKittyKeyboard: kittyKeyboardOptions(config.terminal?.kitty_keyboard ?? true),
        autoFocus: false,
        openConsoleOnError: false,
        useMouse: config.mouse,
        consoleOptions: {
          keyBindings: [{ name: "y", ctrl: true, action: "copy-selection" }],
        },
      } satisfies CliRendererConfig
      const renderer = yield* Effect.gen(function* () {
        if (handoff) {
          handoff.renderer.useMouse = options.useMouse
          handoff.renderer.targetFps = options.targetFps
          return yield* Effect.acquireRelease(Effect.succeed(handoff.renderer), (renderer) =>
            Effect.sync(() => destroyRenderer(renderer)),
          )
        }
        if (process.env.OPENCODE_DRIVE) {
          const { Drive } = yield* Effect.promise(() => import("@supercode/simulation/frontend"))
          return yield* Drive.create(options, input.app.version)
        }
        return yield* Effect.acquireRelease(
          Effect.tryPromise({
            try: () => createCliRenderer(options),
            catch: (error) => (error instanceof Error ? error : new Error(String(error))),
          }),
          (renderer) => Effect.sync(() => destroyRenderer(renderer)),
        )
      })
      renderer.setMaxListeners(15)
      boundHighlighting(getTreeSitterClient())
      const clipboard = yield* Effect.acquireRelease(
        Effect.sync(() => createTuiClipboard(renderer)),
        (clipboard) =>
          Effect.tryPromise(() => clipboard.dispose()).pipe(
            Effect.catch((error) => Effect.sync(() => log("error", "Failed to dispose TUI clipboard", { error }))),
          ),
      )
      const finalizers = new Set<() => Promise<void>>()
      yield* Effect.addFinalizer(() =>
        Effect.promise(async () => {
          const results = await Promise.allSettled([...finalizers].reverse().map((finalizer) => finalizer()))
          results
            .filter((result): result is PromiseRejectedResult => result.status === "rejected")
            .forEach((result) => log("error", "Failed to dispose TUI resource", { error: result.reason }))
        }),
      )
      const shutdown = yield* Latch.make()
      const [routeConsumed, setRouteConsumed] = createSignal(input.reload?.startup.routeConsumed ?? true)
      const [promptConsumed, setPromptConsumed] = createSignal(input.reload?.startup.promptConsumed ?? true)
      const onSighup = () => destroyRenderer(renderer)
      yield* Effect.acquireRelease(
        Effect.sync(() => process.on("SIGHUP", onSighup)),
        () => Effect.sync(() => process.off("SIGHUP", onSighup)),
      )
      renderer.once("destroy", () => shutdown.openUnsafe())
      if (input.reload) {
        const onReload = () => destroyRenderer(renderer)
        yield* Effect.acquireRelease(
          Effect.sync(() => {
            input.reload?.signal.addEventListener("abort", onReload, { once: true })
            if (input.reload?.signal.aborted) onReload()
          }),
          () => Effect.sync(() => input.reload?.signal.removeEventListener("abort", onReload)),
        )
      }
      yield* Effect.tryPromise(async () => {
        const mode = handoff?.mode ?? "dark"
        if (renderer.isDestroyed) return

        await render(() => {
          return (
            <LogProvider log={log}>
              <ExitProvider
                exit={(reason) => {
                  if (renderer.isDestroyed) return
                  exit.reason = reason
                  destroyRenderer(renderer)
                }}
              >
                <EpilogueProvider set={(value) => (exit.epilogue = value)}>
                  <TuiAppProvider value={input.app}>
                    <ErrorBoundary
                      fallback={(error, reset) => (
                        <ClipboardProvider value={clipboard}>
                          <ErrorComponent error={error} reset={reset} mode={mode} />
                        </ClipboardProvider>
                      )}
                    >
                      <TuiPathsProvider
                        value={{
                          cwd: process.cwd(),
                          home: global.home,
                          state: global.state,
                          worktree: global.data + "/worktree",
                        }}
                      >
                        <StorageProvider>
                          <TuiLifecycleProvider
                            value={{
                              add(finalizer) {
                                finalizers.add(finalizer)
                                return () => finalizers.delete(finalizer)
                              },
                            }}
                          >
                            <TuiTerminalEnvironmentProvider
                              value={{
                                platform: process.platform,
                                multiplexer: process.env.TMUX ? "tmux" : process.env.STY ? "screen" : undefined,
                                displayServer: process.env.WAYLAND_DISPLAY
                                  ? "wayland"
                                  : process.env.DISPLAY
                                    ? "x11"
                                    : undefined,
                                variables: input.environment,
                              }}
                            >
                              <TuiStartupProvider
                                value={{
                                  initialRoute: input.reload?.initialState?.intent,
                                  skipInitialLoading: input.reload?.initialState !== undefined,
                                  reload: input.reload
                                    ? {
                                        promptID: input.reload.startup.promptID,
                                        routeConsumed,
                                        promptConsumed,
                                        completeRoute: () => setRouteConsumed(true),
                                        completePrompt: () => setPromptConsumed(true),
                                      }
                                    : undefined,
                                }}
                              >
                                <ClipboardProvider value={clipboard}>
                                  <ArgsProvider {...input.args}>
                                    <ConfigProvider
                                      config={config}
                                      service={input.config}
                                      options={{ terminalSuspend: process.platform !== "win32" }}
                                    >
                                      <Keymap.Provider>
                                        <ToastProvider>
                                          <RouteProvider
                                            initialRoute={
                                              restoredSessionRoute(input.reload?.initialState, input.args.prompt) ??
                                              (input.args.continue
                                                ? {
                                                    type: "session",
                                                    sessionID: "dummy",
                                                  }
                                                : undefined)
                                            }
                                          >
                                            <ClientProvider api={api} url={input.server.endpoint.url} service={service}>
                                              <PermissionProvider>
                                                <DataProvider directory={directory}>
                                                  <LocationProvider>
                                                    <SessionTabsProvider>
                                                      <SessionTerminalsProvider>
                                                        <ThemeProvider source={createThemeSource(global.config)}>
                                                          <ThemeErrorToast />
                                                          <TmuxEscapeToast />
                                                          <LocalProvider>
                                                            <PromptStashProvider>
                                                              <SessionDialogProvider>
                                                                <FrecencyProvider>
                                                                  <PromptHistoryProvider>
                                                                    <PromptRefProvider>
                                                                      <EditorContextProvider>
                                                                        <AttentionProvider>
                                                                          <PanelProvider>
                                                                            <PluginProvider
                                                                              packages={input.packages}
                                                                              directories={pluginDirectories}
                                                                            >
                                                                              <App
                                                                                initialIntent={
                                                                                  input.reload?.initialState?.intent
                                                                                }
                                                                                reportState={input.reload?.reportState}
                                                                              />
                                                                            </PluginProvider>
                                                                          </PanelProvider>
                                                                        </AttentionProvider>
                                                                      </EditorContextProvider>
                                                                    </PromptRefProvider>
                                                                  </PromptHistoryProvider>
                                                                </FrecencyProvider>
                                                              </SessionDialogProvider>
                                                            </PromptStashProvider>
                                                          </LocalProvider>
                                                        </ThemeProvider>
                                                      </SessionTerminalsProvider>
                                                    </SessionTabsProvider>
                                                  </LocationProvider>
                                                </DataProvider>
                                              </PermissionProvider>
                                            </ClientProvider>
                                          </RouteProvider>
                                        </ToastProvider>
                                      </Keymap.Provider>
                                    </ConfigProvider>
                                  </ArgsProvider>
                                </ClipboardProvider>
                              </TuiStartupProvider>
                            </TuiTerminalEnvironmentProvider>
                          </TuiLifecycleProvider>
                        </StorageProvider>
                      </TuiPathsProvider>
                    </ErrorBoundary>
                  </TuiAppProvider>
                </EpilogueProvider>
              </ExitProvider>
            </LogProvider>
          )
        }, renderer)
        if (handoff) {
          renderer.once(CliRenderEvents.FRAME, handoff.complete)
          renderer.requestRender()
        }
      })
      yield* shutdown.await
      return { epilogue: exit.epilogue, reason: exit.reason }
    }),
  )
  yield* Effect.sync(() => {
    if (result.reason !== undefined)
      process.stderr.write((cliErrorMessage(result.reason) ?? errorFormat(result.reason)) + "\n")
    if (result.epilogue && !input.reload?.signal.aborted) process.stdout.write(result.epilogue + "\n")
  })
})

function SessionDialogProvider(props: ParentProps) {
  const route = useRoute()
  const data = useData()
  const client = useClient()
  const toast = useToast()
  return (
    <DialogProvider
      scope={() => (route.data.type === "session" ? route.data.sessionID : undefined)}
      onInterrupt={() => {
        if (route.data.type !== "session" || data.session.status(route.data.sessionID) !== "running") return false
        void client.api.session
          .interrupt({
            sessionID: route.data.sessionID,
            resume: hasQueuedPrompt(data.session.pending.list(route.data.sessionID)),
          })
          .catch(toast.error)
        return true
      }}
    >
      {props.children}
    </DialogProvider>
  )
}

function App(props: { initialIntent?: TuiReloadIntent; reportState?: (state: TuiReloadState) => void }) {
  const _log = useLog({ component: "app" })
  const app = useTuiApp()
  const startup = useTuiStartup()
  const config = useConfig()
  const devtools = createMemo(() => config.data.debug?.devtools ?? app.channel === "local")
  const route = useRoute()
  const dimensions = useTerminalDimensions()
  const renderer = useRenderer()
  const dialog = useDialog()
  const local = useLocal()
  const sessionTabs = useSessionTabs()
  const panels = usePanel()
  const keymap = Keymap.use()
  const shortcuts = Keymap.useShortcuts()
  const event = useEvent()
  const client = useClient()
  const toast = useToast()
  const theme = useTheme()
  const data = useData()
  const location = useLocation()
  const exit = useExit()
  const promptRef = usePromptRef()
  const plugins = usePlugin()
  const clipboard = useClipboard()
  const terminalEnvironment = useTuiTerminalEnvironment()
  const [harnessCapabilities, setHarnessCapabilities] = createSignal<readonly HarnessCapabilitySnapshot[]>([])
  const harnessLocation = () => {
    const current =
      route.data.type === "session" ? (data.session.get(route.data.sessionID)?.location ?? location.ref) : undefined
    return harnessCreateLocation({
      mode: config.data.session.new_location,
      launchDirectory: data.location.default().directory,
      current,
      unavailable: location.error?.location,
    })
  }
  const refreshHarnessCapabilities = () =>
    client.api.harness
      .capability({ location: harnessLocation() })
      .then(setHarnessCapabilities)
      .catch(() => setHarnessCapabilities([]))
  const createHarness = async (provider: HarnessProvider) => {
    const label = provider === "codex" ? "Codex" : "Claude"
    try {
      const target = harnessLocation()
      const capabilities = await client.api.harness.capability({ location: target })
      setHarnessCapabilities(capabilities)
      if (!canCreateHarness(capabilities, provider)) return
      await createHarnessSession({
        api: client.api.harness,
        provider,
        location: target,
        sync: (sessionID) => data.session.sync(sessionID),
        navigate: (sessionID) => route.navigate({ type: "session", sessionID }),
      })
      dialog.clear()
    } catch (error) {
      toast.show({ title: `Could not create ${label} session`, message: errorMessage(error), variant: "error" })
    }
  }
  createEffect(() => {
    if (client.connection.status() !== "connected") {
      setHarnessCapabilities([])
      return
    }
    void refreshHarnessCapabilities()
  })
  onCleanup(
    client.event.on("config.updated", () => {
      if (client.connection.status() !== "connected") return
      void refreshHarnessCapabilities()
    }),
  )
  let reloadIntent = props.initialIntent
  createEffect(() => {
    if (!props.reportState || !startup.reload) return
    if (route.data.type === "session") {
      if (route.data.sessionID === "dummy") return
      startup.reload.completeRoute()
      reloadIntent = { type: "session", sessionID: route.data.sessionID }
    }
    if (route.data.type === "home") {
      const current = location.ref ?? route.data.location ?? data.location.default()
      reloadIntent = {
        type: "home",
        location:
          current.workspaceID === undefined
            ? { directory: current.directory }
            : { directory: current.directory, workspaceID: current.workspaceID },
      }
    }
    if (!reloadIntent) return
    props.reportState({
      intent: reloadIntent,
      startup: {
        routeConsumed: startup.reload.routeConsumed(),
        promptConsumed: startup.reload.promptConsumed(),
        promptID: startup.reload.promptID,
      },
    })
  })
  createEffect(() => {
    if (client.connection.status() !== "connected") return
    if (route.data.type !== "session") return
    const session = data.session.get(route.data.sessionID)
    if (!session) return
    if (data.session.creating(session.id)) return
    if (terminalEnvironment.variables === undefined) return
    void client.api.session
      .environment({ sessionID: session.id, variables: terminalEnvironment.variables })
      .catch(toast.error)
  })
  const [openSessions, setOpenSessions] = createSignal<SessionInfo[]>([])
  // Toast once when an MCP server enters a failed or needs-auth state so the user knows to act,
  // without having to open the status panel. Tracking the last alerted status avoids re-toasting
  // the same problem on every refresh while still re-alerting if the state changes.
  const mcpAlerted: Record<string, string> = {}
  createEffect(() => {
    for (const server of data.location.mcp.server.list() ?? []) {
      const status = server.status
      if (status.status !== "failed" && status.status !== "needs_auth") {
        delete mcpAlerted[server.name]
        continue
      }
      if (mcpAlerted[server.name] === status.status) continue
      mcpAlerted[server.name] = status.status
      if (status.status === "needs_auth") {
        toast.show({
          variant: "warning",
          title: "MCP server needs authentication",
          message: `Connect "${server.name}" to use its tools.`,
          action: { label: "Open MCP servers", run: () => keymap.dispatch("mcp.list") },
        })
        continue
      }
      const shortcut = shortcuts.get("mcp.list")
      toast.show({
        variant: "error",
        title: `MCP server failed: ${server.name}`,
        message: shortcut ? `Press ${shortcut} to view details.` : "Open MCP servers to view details.",
        action: { label: "Open MCP servers", run: () => keymap.dispatch("mcp.list") },
      })
    }
  })

  const copyOnSelectEnabled = () =>
    (config.data.terminal?.copy ?? (process.platform === "win32" ? "manual" : "select")) === "select"

  // Selection copy/dismiss must precede both app bindings and the terminal pane's raw key forwarding.
  const offSelectionKeys = keymap.intercept(
    "key",
    ({ event }) => {
      Selection.handleSelectionKey(renderer, toast, event, clipboard, copyOnSelectEnabled())
    },
    { priority: 101 },
  )
  onCleanup(() => {
    offSelectionKeys()
  })

  // Wire up console copy-to-clipboard via opentui's onCopySelection callback
  renderer.console.onCopySelection = async (text: string) => {
    if (!text || text.length === 0) return

    await clipboard
      .write(text)
      .then((result) => toast.show(copyNotice(result)))
      .catch(toast.error)

    renderer.clearSelection()
  }
  const terminalTitleEnabled = () => config.data.terminal?.title ?? true
  const pasteSummaryEnabled = () => config.data.prompt?.paste !== "full"
  // The session tree takes its columns where they fit and steps aside where they do not; a drag on
  // its edge keeps whatever the user chose, remembered with the pane layout.
  const [treeLayout, updateLayout] = useStorage().store<{ sidebarWidth?: number; paneWidth?: number }>("layout", {
    initial: {},
  })
  const treeWidth = () => (dimensions().width >= SIDEBAR_MIN_WIDTH ? (treeLayout.sidebarWidth ?? SIDEBAR_WIDTH) : 0)
  const treeResize = createPaneResize({
    value: () => treeWidth(),
    defaultValue: () => SIDEBAR_WIDTH,
    clamp: (width) => clampSidebarWidth(width, dimensions().width),
    fromMouse: (event) => event.x + 1,
    contains: (event, width) => event.x >= width - 2 && event.x <= width - 1,
    onCommit: (width) =>
      void updateLayout((draft) => {
        draft.sidebarWidth = width
      }).catch((error) => console.error("Failed to persist the TUI layout", error)),
  })
  let _treeRelease = false
  const finishTreeResize = (event: Parameters<typeof treeResize.onMouseUp>[0]) => {
    if (treeResize.resizing()) {
      _treeRelease = true
      queueMicrotask(() => {
        _treeRelease = false
      })
    }
    treeResize.onMouseUp(event)
  }

  // Measure the prospective split layout, even while full-screen hides the tree.
  // Panes measure the content column, not the terminal: the sidebar's columns are not theirs.
  createEffect(() => panels.setWidth(dimensions().width - treeWidth()))
  createEffect(() => {
    const current = panels.current()
    if (!current || (route.data.type === "session" && route.data.sessionID === current.sessionID)) return
    panels.close()
  })

  createEffect(() => {
    renderer.useMouse = config.data.mouse
  })

  createEffect(() => applyKittyKeyboard(renderer, config.data.terminal?.kitty_keyboard ?? true))

  let active: { id: string; title?: string } | undefined
  createEffect(() => {
    const session = route.data.type === "session" ? data.session.get(route.data.sessionID) : undefined
    if (session) active = { id: session.id, title: session.title }
    if (!terminalTitleEnabled()) return

    if (route.data.type === "home") {
      renderer.setTerminalTitle("Supercode")
      return
    }

    if (route.data.type === "session") {
      const title = session?.title
      if (!title || isFallbackTitle(title)) {
        renderer.setTerminalTitle("Supercode")
        return
      }

      renderer.setTerminalTitle(`SC | ${title.length > 40 ? title.slice(0, 37) + "…" : title}`)
      return
    }

    if (route.data.type === "plugin") {
      renderer.setTerminalTitle(`SC | ${route.data.name}`)
      return
    }

    if (route.data.type === "settings") renderer.setTerminalTitle("SC | Settings")
  })

  const args = useArgs()
  const startupPrompt = args.prompt ? { text: args.prompt, files: [], agents: [], pasted: [] } : undefined
  onMount(() => {
    batch(() => {
      if (args.agent) local.agent.set(args.agent)
      if (args.model) {
        const { providerID, modelID } = parse(args.model)
        if (!providerID || !modelID)
          return toast.show({
            variant: "warning",
            message: `Invalid model format: ${args.model}`,
            duration: 3000,
          })
        local.model.set({ providerID, modelID }, { recent: true })
      }
      if (args.sessionID && !args.fork) {
        route.navigate({
          type: "session",
          sessionID: args.sessionID,
          prompt: startupPrompt,
        })
      }
    })
  })

  let continued = false
  createEffect(() => {
    if (continued || !args.continue) return
    continued = true
    const location = data.location.default()
    void client.api.session
      .list({
        limit: 1,
        order: "desc",
        parentID: null,
        directory: location.directory,
      })
      .then((response) => {
        const match = response.data[0]?.id
        if (!match) return
        if (!args.fork) {
          route.navigate({ type: "session", sessionID: match, prompt: startupPrompt })
          return
        }
        void client.api.session
          .fork({ sessionID: match })
          .then((result) => route.navigate({ type: "session", sessionID: result.id, prompt: startupPrompt }))
          .catch(toast.error)
      })
      .catch(toast.error)
  })

  // Handle --session with --fork once.
  let forked = false
  createEffect(() => {
    if (forked || !args.sessionID || !args.fork) return
    forked = true
    void client.api.session
      .fork({ sessionID: args.sessionID })
      .then((result) => route.navigate({ type: "session", sessionID: result.id, prompt: startupPrompt }))
      .catch(toast.error)
  })

  const connected = useConnected()
  const appCommands = createMemo(() =>
    [
      {
        name: COMMAND_PALETTE_COMMAND,
        title: "Show command palette",
        category: "System",
        palette: undefined,
        run: () => {
          dialog.replace(() => <CommandPaletteDialog />)
        },
      },
      {
        name: "session.list",
        title: "Switch session",
        category: "Session",
        suggested: data.session.list().length > 0,
        slash: { name: "sessions", aliases: ["resume", "continue"] },
        run: () => {
          dialog.replace(() => <DialogSessionList />)
        },
      },
      {
        name: "session.new",
        title: "New session",
        suggested: route.data.type === "session",
        category: "Session",
        slash: { name: "new" },
        run: () => {
          const model = local.model.current()
          const agent = local.agent.current()
          const current =
            route.data.type === "session"
              ? (data.session.get(route.data.sessionID)?.location ?? location.ref)
              : undefined
          route.navigate({
            type: "home",
            location: newSessionLocation(
              config.data.session.new_location,
              data.location.default().directory,
              current,
              location.error?.location,
            ),
          })
          if (agent) local.agent.set(agent.id)
          if (model) local.model.set(model)
          dialog.clear()
        },
      },
      {
        name: "session.harness.codex.new",
        title: "New Codex session",
        description: "Start a server-owned Codex session",
        category: "Session",
        suggested: () => canCreateHarness(harnessCapabilities(), "codex"),
        enabled: () => canCreateHarness(harnessCapabilities(), "codex"),
        slash: { name: "codex", aliases: ["new-codex"] },
        run: () => createHarness("codex"),
      },
      {
        name: "session.harness.claude.new",
        title: "New Claude session",
        description: "Start a server-owned Claude session",
        category: "Session",
        suggested: () => canCreateHarness(harnessCapabilities(), "claude"),
        enabled: () => canCreateHarness(harnessCapabilities(), "claude"),
        slash: { name: "claude", aliases: ["new-claude"] },
        run: () => createHarness("claude"),
      },
      {
        name: "session.clear",
        title: "Clear session",
        category: "Session",
        slash: { name: "clear" },
        run: () => {
          const model = local.model.current()
          const agent = local.agent.current()
          const current =
            route.data.type === "session"
              ? (data.session.get(route.data.sessionID)?.location ?? location.ref)
              : undefined
          sessionTabs.close()
          route.navigate({
            type: "home",
            location: newSessionLocation(
              config.data.session.new_location,
              data.location.default().directory,
              current,
              location.error?.location,
            ),
          })
          if (agent) local.agent.set(agent.id)
          if (model) local.model.set(model)
          dialog.clear()
        },
      },
      {
        name: "open.menu",
        title: "Open session or project",
        category: "Session",
        slash: { name: "open", aliases: ["projects", "project"] },
        run: () => {
          if (dialog.key === DialogOpenKey) return
          dialog.replace(() => <DialogOpen sessions={openSessions()} onLoad={setOpenSessions} />, undefined, {
            key: DialogOpenKey,
            size: "large",
          })
        },
      },
      ...Array.from({ length: 9 }, (_, i) => ({
        name: `session.quick_switch.${i + 1}`,
        title: `Switch to session in quick slot ${i + 1}`,
        category: "Session",
        palette: undefined,
        enabled: () => !sessionTabs.enabled(),
        run: () => local.session.quickSwitch(i + 1),
      })),
      {
        name: "session.tab.next",
        title: "Next tab",
        category: "Session",
        palette: undefined,
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.cycle(1),
      },
      {
        name: "session.tab.previous",
        title: "Previous tab",
        category: "Session",
        palette: undefined,
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.cycle(-1),
      },
      {
        name: "session.tab.next_unread",
        title: "Next unread tab",
        category: "Session",
        palette: undefined,
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.cycleUnread(1),
      },
      {
        name: "session.tab.previous_unread",
        title: "Previous unread tab",
        category: "Session",
        palette: undefined,
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.cycleUnread(-1),
      },
      {
        name: "session.tab.close",
        title: "Close tab",
        category: "Session",
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.close(),
      },
      {
        name: "session.tab.reopen",
        title: "Reopen closed tab",
        category: "Session",
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.reopen(),
      },
      ...Array.from({ length: 10 }, (_, i) => ({
        name: `session.tab.select.${i + 1}`,
        title: `Switch to tab ${i + 1}`,
        category: "Session",
        palette: undefined,
        enabled: sessionTabs.enabled,
        run: () => sessionTabs.selectIndex(i),
      })),
      {
        name: "model.list",
        title: "Switch model",
        suggested: true,
        category: "Agent",
        slash: { name: "models" },
        run: () => {
          dialog.replace(() => <DialogModel />)
        },
      },
      {
        name: "model.cycle_recent",
        title: "Model cycle",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.model.cycle(1)
        },
      },
      {
        name: "model.cycle_recent_reverse",
        title: "Model cycle reverse",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.model.cycle(-1)
        },
      },
      {
        name: "model.cycle_favorite",
        title: "Favorite cycle",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.model.cycleFavorite(1)
        },
      },
      {
        name: "model.cycle_favorite_reverse",
        title: "Favorite cycle reverse",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.model.cycleFavorite(-1)
        },
      },
      {
        name: "agent.list",
        title: "Switch agent",
        category: "Agent",
        slash: { name: "agents" },
        run: () => {
          dialog.replace(() => <DialogAgent />)
        },
      },
      {
        name: "mcp.list",
        title: "MCP servers",
        category: "Agent",
        run: () => {
          dialog.replace(() => <DialogMcp />)
        },
      },
      {
        name: "agent.cycle",
        title: "Agent cycle",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.agent.move(1)
        },
      },
      {
        name: "agent.cycle.reverse",
        title: "Agent cycle reverse",
        category: "Agent",
        palette: undefined,
        run: () => {
          local.agent.move(-1)
        },
      },
      {
        name: "variant.cycle",
        title: "Variant cycle",
        category: "Agent",
        run: () => {
          local.model.variant.cycle()
        },
      },
      {
        name: "variant.list",
        title: "Switch model variant",
        category: "Agent",
        palette: local.model.variant.list().length === 0 ? undefined : (true as const),
        slash: { name: "variants", aliases: ["thinking", "effort"], arguments: true as const },
        run: (input?: string) => {
          const arg = (input ?? "").trim().toLowerCase()
          if (arg === "ultracode" || arg === "high" || arg === "off") {
            const sessionID = route.data.type === "session" ? route.data.sessionID : undefined
            if (!sessionID)
              return toast.show({ title: "Ultracode", message: "Open a session first.", variant: "warning" })
            const session = data.session.get(sessionID)
            const on = arg === "ultracode"
            void client.api.session
              .update({ sessionID, metadata: { ...(session?.metadata ?? {}), ultracode: on } })
              .then(() =>
                toast.show({
                  title: on ? "Ultracode on" : "Ultracode off",
                  message: on
                    ? "Each substantive task is planned as a dynamic workflow."
                    : "Back to normal orchestration.",
                  variant: "info",
                }),
              )
              .catch(toast.error)
            return
          }
          dialog.replace(() => <DialogEffort />)
        },
      },
      {
        name: "provider.connect",
        title: "Connect an integration",
        suggested: !connected(),
        slash: { name: "connect" },
        run: () => {
          dialog.replace(() => (
            <DialogIntegration
              onConnected={(providerID) => dialog.replace(() => <DialogModel providerID={providerID} />)}
            />
          ))
        },
        category: "Integration",
      },
      {
        name: "supercode.settings",
        title: "Open settings",
        suggested: true,
        slash: { name: "settings" },
        run: () => {
          dialog.clear()
          openSettings(route)
        },
        category: "System",
      },
      {
        name: "supercode.status",
        title: "View status",
        slash: { name: "status" },
        run: () => {
          dialog.replace(() => <DialogStatus />)
        },
        category: "System",
      },
      ...(client.restart
        ? [
            {
              name: "service.restart",
              title: "Restart service",
              slash: { name: "restart" },
              run: async () => {
                const restart = client.restart
                if (!restart) return
                dialog.clear()
                toast.show({ variant: "info", message: "Restarting service…", duration: 30000 })
                // restart resolves once the replacement service is healthy; the
                // event stream reattaches through the reconnect loop.
                await restart()
                  .then(() => toast.show({ variant: "success", message: "Service restarted" }))
                  .catch(toast.error)
              },
              category: "System",
            },
          ]
        : []),
      {
        name: "location.reload",
        title: "Reload configuration",
        slash: { name: "reload" },
        run: async () => {
          dialog.clear()
          toast.show({ variant: "info", message: "Reloading configuration…", duration: 30000 })
          await client.api.location
            .reload()
            .then(() => {
              toast.show({ variant: "success", message: "Configuration reloaded" })
            })
            .catch(toast.error)
        },
        category: "System",
      },
      {
        name: "supercode.debug",
        title: "View debug info",
        slash: { name: "debug" },
        run: () => {
          dialog.replace(() => <DialogDebug />)
        },
        category: "System",
      },
      {
        name: "theme.switch",
        title: "Switch theme",
        slash: { name: "themes" },
        run: () => {
          dialog.replace(() => <DialogThemeList />)
        },
        category: "System",
      },
      {
        name: "help.show",
        title: "Help",
        slash: { name: "help" },
        run: () => {
          dialog.replace(() => <DialogHelp />)
        },
        category: "System",
      },
      {
        name: "app.exit",
        title: "Exit the app",
        slash: { name: "exit", aliases: ["quit", "q"] },
        run: () => exit(),
        category: "System",
      },
      {
        name: "app.debug",
        title: "Toggle debug panel",
        category: "System",
        palette: undefined,
        run: () => {
          renderer.toggleDebugOverlay()
          dialog.clear()
        },
      },
      {
        name: "app.console",
        title: "Toggle console",
        category: "System",
        run: () => {
          renderer.console.toggle()
          dialog.clear()
        },
      },
      {
        name: "terminal.suspend",
        title: "Suspend terminal",
        category: "System",
        palette: undefined,
        enabled: process.platform !== "win32",
        run: () => {
          renderer.suspend()
          process.once("SIGCONT", () => renderer.resume())
          process.kill(0, "SIGTSTP")
        },
      },
      {
        name: "terminal.title.toggle",
        title: terminalTitleEnabled() ? "Disable terminal title" : "Enable terminal title",
        category: "System",
        palette: undefined,
        run: () => {
          const next = !terminalTitleEnabled()
          if (!next) renderer.setTerminalTitle("")
          void config
            .update((draft) => {
              draft.terminal = { ...draft.terminal, title: next }
            })
            .catch(toast.error)
          dialog.clear()
        },
      },
      {
        name: "app.toggle.animations",
        title: (config.data.animations ?? true) ? "Disable animations" : "Enable animations",
        category: "System",
        palette: undefined,
        run: () => {
          void config
            .update((draft) => {
              draft.animations = !(config.data.animations ?? true)
            })
            .catch(toast.error)
          dialog.clear()
        },
      },
      {
        name: "app.toggle.file_context",
        title: (config.data.prompt?.editor ?? true) ? "Disable file context" : "Enable file context",
        category: "System",
        palette: undefined,
        run: () => {
          void config
            .update((draft) => {
              draft.prompt = { ...draft.prompt, editor: !(config.data.prompt?.editor ?? true) }
            })
            .catch(toast.error)
          dialog.clear()
        },
      },
      {
        name: "app.toggle.diffwrap",
        title: (config.data.diffs?.wrap ?? "word") === "word" ? "Disable diff wrapping" : "Enable diff wrapping",
        category: "System",
        palette: undefined,
        run: () => {
          void config
            .update((draft) => {
              draft.diffs = {
                ...draft.diffs,
                wrap: (config.data.diffs?.wrap ?? "word") === "word" ? "none" : "word",
              }
            })
            .catch(toast.error)
          dialog.clear()
        },
      },
      {
        name: "app.toggle.paste_summary",
        title: pasteSummaryEnabled() ? "Disable paste summary" : "Enable paste summary",
        category: "System",
        palette: undefined,
        run: () => {
          void config
            .update((draft) => {
              draft.prompt = { ...draft.prompt, paste: pasteSummaryEnabled() ? "full" : "compact" }
            })
            .catch(toast.error)
          dialog.clear()
        },
      },
    ].map(
      ({ name, category, ...command }) =>
        ({
          id: name,
          group: category,
          bind: false,
          palette: true as const,
          ...command,
        }) satisfies KeymapCommand,
    ),
  )

  Keymap.createLayer(() => ({
    mode: "global",
    commands: appCommands(),
  }))

  Keymap.createLayer(() => ({
    bindings: appBindingCommands,
  }))

  Keymap.createLayer(() => ({
    mode: "global",
    bindings: appGlobalBindingCommands,
  }))

  Keymap.createLayer(() => ({
    mode: "global",
    enabled: sessionTabs.enabled,
    bindings: sessionTabBindingCommands,
  }))

  Keymap.createLayer(() => ({
    mode: "global",
    enabled: () => !sessionTabs.enabled(),
    bindings: pinnedSessionBindingCommands,
  }))

  Keymap.createLayer(() => ({
    enabled: () => {
      const current = promptRef.current
      if (!current?.focused) return true
      return current.current.text === ""
    },
    bindings: ["app.exit"],
  }))

  event.on("tui.command.execute", (evt, { directory }) => {
    if (directory !== (location.current?.directory ?? data.location.default().directory)) return
    keymap.dispatch(evt.data.command)
  })

  event.on("tui.toast.show", (evt, { directory }) => {
    if (directory !== (location.current?.directory ?? data.location.default().directory)) return
    toast.show({
      title: evt.data.title,
      message: evt.data.message,
      variant: evt.data.variant,
      duration: evt.data.duration,
    })
  })

  event.on("tui.session.select", (evt, { directory }) => {
    if (directory !== (location.current?.directory ?? data.location.default().directory)) return
    route.navigate({
      type: "session",
      sessionID: evt.data.sessionID,
    })
  })

  event.on("session.moved", (evt) => {
    setOpenSessions((sessions) =>
      sessions.map((session) => (session.id !== evt.data.sessionID ? session : moveOpenSession(session, evt))),
    )
  })

  event.on("session.deleted", (evt) => {
    setOpenSessions((sessions) => sessions.filter((session) => session.id !== evt.data.sessionID))
    if (route.data.type === "session" && route.data.sessionID === evt.data.sessionID) {
      const title = active?.id === evt.data.sessionID ? active.title : undefined
      route.navigate({ type: "home" })
      toast.show({
        variant: "info",
        message: title ? `Session "${title}" was deleted` : "The current session was deleted",
      })
    }
  })

  // Suppress the full-screen overlay for transient startup and event-stream retry states.
  // Initial connection gets a longer grace period; retries surface more quickly.
  const [showReconnecting, setShowReconnecting] = createSignal(false)
  let reconnectTimer: ReturnType<typeof setTimeout> | undefined
  createEffect(() => {
    if (reconnectTimer) {
      clearTimeout(reconnectTimer)
      reconnectTimer = undefined
    }
    const status = client.connection.status()
    if (status === "connected") {
      setShowReconnecting(false)
      return
    }
    reconnectTimer = setTimeout(
      () => {
        reconnectTimer = undefined
        setShowReconnecting(true)
      },
      status === "reconnecting" ? 1000 : 5000,
    ).unref()
  })
  onCleanup(() => {
    if (reconnectTimer) clearTimeout(reconnectTimer)
  })

  return (
    <box
      width={dimensions().width}
      height={dimensions().height}
      flexDirection="column"
      backgroundColor={theme.background.base}
      onMouseDown={(evt) => {
        if (copyOnSelectEnabled()) return
        if (evt.button !== MouseButton.RIGHT) return

        if (!Selection.copy(renderer, toast, clipboard)) return
        evt.preventDefault()
        evt.stopPropagation()
      }}
      onMouseUp={
        copyOnSelectEnabled() ? (event) => Selection.copyOnSelectRelease(event, renderer, toast, clipboard) : undefined
      }
    >
      <box
        flexGrow={1}
        minHeight={0}
        flexDirection="row"
        position="relative"
        onMouseDrag={treeResize.onMouseDrag}
        onMouseDragEnd={finishTreeResize}
        onMouseUp={finishTreeResize}
      >
        <box flexGrow={1} minWidth={0} flexDirection="row">
          <Show when={treeWidth() > 0 && (route.data.type === "session" || route.data.type === "home")}>
            <SessionTree
              sessionID={route.data.type === "session" ? route.data.sessionID : undefined}
              width={treeWidth()}
              resizing={() => treeResize.resizing()}
            />
            {/* The bar paints inside the edge, so the sidebar's own border keeps its column. */}
            <PaneResizeHandle resize={treeResize} left={treeWidth() - 2} highlight="left" />
          </Show>
          <box flexGrow={1} minWidth={0} flexDirection="column">
            <Show when={plugins.ready()}>
              <box flexGrow={1} minHeight={0} flexDirection="column">
                <Switch>
                  <Match when={route.data.type === "home"}>
                    <Home />
                  </Match>
                  <Match when={route.data.type === "session"}>
                    <Show when={route.data.type === "session" ? route.data.sessionID : undefined} keyed>
                      {(sessionID) => <SessionFrame sessionID={sessionID} />}
                    </Show>
                  </Match>
                  <Match when={route.data.type === "plugin"}>
                    <PluginRoute
                      fallback={(id, name) => (
                        <PluginRouteMissing id={id} name={name} onHome={() => route.navigate({ type: "home" })} />
                      )}
                    />
                  </Match>
                  <Match when={route.data.type === "settings"}>
                    <SettingsPage />
                  </Match>
                </Switch>
              </box>
              <Slot path="app" />
              <Show when={route.data.type === "settings" || route.data.type === "plugin"}>
                <DialogSheet />
              </Show>
            </Show>
          </box>
        </box>
      </box>
      <Show when={devtools()}>
        <DevToolsBar />
      </Show>
      <Show when={!startup.skipInitialLoading}>
        <StartupLoading ready={plugins.settled} />
      </Show>
      <Show when={showReconnecting()}>
        <Reconnecting managed={client.restart !== undefined} />
      </Show>
      <MigrationOverlay />
      <Toast />
    </box>
  )
}
