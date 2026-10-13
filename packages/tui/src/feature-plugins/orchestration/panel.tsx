import type { WorkflowRun } from "@supercode/client"
import type { ConnectionStatus, PanelInput } from "@supercode/plugin/tui/context"
import type { Plugin } from "@supercode/plugin/tui"
import { TextAttributes } from "@opentui/core"
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import { clock, SEP } from "../../component/progress/format"
import { live } from "../../component/progress/pipeline"
import { pulseAt, useNow } from "../../component/progress/pulse"
import { currentRun, orchestration } from "../../context/orchestration"
import { lines } from "./evidence"
import {
  freshnessLabel,
  latestWrite,
  panelCounts,
  panelRows,
  quiet,
  rowMeta,
  type PanelRow,
  type RowState,
} from "./panel-model"

type Context = Plugin.Context

/** Content name this plugin registers with `ui.panel`; the slot renders only for it. */
export const PANEL = "workflow"

/** State glyphs; colour never carries the state alone, every row also names it. */
const STATE_GLYPH: Record<RowState, string> = {
  pending: "○",
  ready: "○",
  blocked: "⊘",
  running: "◐",
  waiting: "◌",
  completed: "✓",
  failed: "×",
  cancelled: "×",
  timed_out: "×",
  interrupted: "○",
  unknown: "?",
}

const RUN_TONE: Record<WorkflowRun["status"], RowState> = {
  queued: "pending",
  running: "running",
  waiting: "waiting",
  paused: "interrupted",
  failed: "failed",
  completed: "completed",
  cancelled: "cancelled",
}

/** Initial-cursor candidates: the first row in one of these states is focused for the user. */
const FOCUS = new Set<RowState>(["running", "waiting", "ready", "blocked", "failed", "timed_out"])

export function workflowPanelPreference(context: Context) {
  return context.storage.store("panel", { initial: { enabled: false } })
}

/** Persist the panel preference; the store key and its error text live once. */
function setEnabled(context: Context, enabled: boolean) {
  const [, update] = workflowPanelPreference(context)
  return update((draft) => {
    draft.enabled = enabled
  }).catch((error) => console.error("Failed to persist the workflow panel preference", error))
}

/** Close the panel and persist "don't reopen" so entering sessions stays opt-in. */
export function closeWorkflowPanel(context: Context) {
  context.ui.panel.close()
  void setEnabled(context, false)
  context.keymap.dispatch("pane.focus.left")
}

/**
 * Keeps the panel preference durable across sessions and restarts, reopens it
 * when the user enters a session that has workflow state, and owns the toggle
 * command. The default (preference off) never opens anything.
 */
export function WorkflowPanelControl(props: {
  context: Context
  /** Loads a session's runs and step detail; the plugin's existing refresh path. */
  onSync: (sessionID: string) => Promise<void>
}) {
  const context = props.context
  const [preference] = workflowPanelPreference(context)
  const route = createMemo(() => context.ui.router.current())
  const sessionID = createMemo(() => {
    const current = route()
    if (current.type !== "session") return undefined
    return context.data.session.root(current.sessionID)
  })

  // Auto-open when entering a session, once its runs are known and only with the
  // preference on. Once decided — opened, skipped or explicitly closed — the entry
  // stays disarmed until the user enters another session.
  const [armed, setArmed] = createSignal<string>()
  createEffect(on(sessionID, (id) => setArmed(id)))
  createEffect(() => {
    const id = armed()
    if (!id || !preference.enabled) return
    const runs = orchestration.runs[id]
    if (runs === undefined) return
    setArmed(undefined)
    const current = context.ui.panel.current()
    if (current?.name === PANEL && current.sessionID === id) return
    if (currentRun(id)) context.ui.panel.open(PANEL)
  })

  context.keymap.layer(() => ({
    mode: "global",
    enabled: () => sessionID() !== undefined,
    commands: [
      {
        id: "workflow.panel",
        title: "Workflow panel",
        description: "Show or hide the live workflow panel beside this session",
        group: "Session",
        palette: true,
        bind: "<leader>shift+w",
        async run() {
          const id = sessionID()
          if (!id) return
          const current = context.ui.panel.current()
          if (current?.name === PANEL && current.sessionID === id) {
            closeWorkflowPanel(context)
            return
          }
          await props.onSync(id)
          if (!context.ui.panel.open(PANEL)) {
            context.ui.toast.show({ message: "The workflow panel opens beside a session", variant: "info" })
            return
          }
          void setEnabled(context, true)
        },
      },
    ],
  }))
  return null
}

/**
 * The live panel: runtime steps as a compact tree with authoritative state,
 * elapsed time and freshness, and read-only drill-down to the session behind a row.
 */
export function WorkflowPanel(props: {
  context: Context
  /** Route session the panel is open for; runs and tasks are keyed by its root. */
  sessionID: string
  input: PanelInput
  onClose: () => void
}) {
  const context = props.context
  const theme = () => context.theme
  const root = createMemo(() => context.data.session.root(props.sessionID))
  const run = createMemo(() => currentRun(root()))
  const steps = createMemo(() => {
    const id = run()?.id
    return (id ? orchestration.steps[id] : undefined) ?? []
  })
  const tasks = createMemo(() => orchestration.tasks[root()] ?? [])
  const activeRun = createMemo(() => {
    const item = run()
    return item !== undefined && live(item)
  })
  const now = useNow(() => true)
  const pulse = () => pulseAt(now(), activeRun())
  const [collapsed, setCollapsed] = createSignal<ReadonlySet<string>>(new Set())
  const rows = createMemo(() => (run() ? panelRows(steps(), tasks(), collapsed()) : []))
  // Counts describe the whole run, so collapsing a group never changes them.
  const allRows = createMemo(() => (run() ? panelRows(steps(), tasks(), new Set()) : []))
  const counts = createMemo(() => panelCounts(allRows()))
  const [selected, setSelected] = createSignal<string>()
  const fallback = createMemo(() => {
    const index = rows().findIndex((row) => FOCUS.has(row.state))
    return index < 0 ? 0 : index
  })
  const at = createMemo(() => {
    const index = rows().findIndex((row) => row.id === selected())
    return index < 0 ? Math.min(fallback(), Math.max(0, rows().length - 1)) : index
  })
  const current = (): PanelRow | undefined => rows()[at()]
  const move = (delta: number) => {
    const next = rows()[Math.max(0, Math.min(rows().length - 1, at() + delta))]
    if (next) setSelected(next.id)
  }
  const open = () => {
    const row = current()
    if (!row) return
    if (!row.sessionID) {
      context.ui.toast.show({ message: "No session behind this row yet", variant: "info" })
      return
    }
    context.ui.router.navigate({ type: "session", sessionID: row.sessionID })
  }
  const collapse = () => {
    const row = current()
    if (!row?.group) return
    setCollapsed((list) => {
      const next = new Set(list)
      if (next.has(row.id)) next.delete(row.id)
      else next.add(row.id)
      return next
    })
  }
  /** The newest runtime write this panel can see for its run; recomputed only when state changes. */
  const updated = createMemo(() => {
    const item = run()
    return item ? latestWrite(item, steps(), tasks()) : undefined
  })

  const tone = (state: RowState) => {
    const text = theme().text
    if (state === "running") return text.activity
    if (state === "failed" || state === "timed_out") return text.feedback.error.base
    if (state === "blocked" || state === "waiting") return text.feedback.warning.base
    if (state === "completed") return text.base
    return text.muted
  }

  context.keymap.layer(() => ({
    priority: 20,
    enabled: () => props.input.focused,
    commands: [
      { bind: "up,k", title: "Previous row", group: "Workflow", run: () => move(-1) },
      { bind: "down,j", title: "Next row", group: "Workflow", run: () => move(1) },
      { bind: "return", title: "Open the session behind the row", group: "Workflow", run: open },
      {
        bind: "space",
        title: "Collapse or expand the group",
        group: "Workflow",
        enabled: () => current()?.group === true,
        run: collapse,
      },
      {
        bind: "f",
        title: "Toggle panel fullscreen",
        group: "Workflow",
        enabled: () => props.input.presentation === "panel",
        run: () => props.input.toggleFullscreen(),
      },
      { bind: "escape", title: "Close panel", group: "Workflow", run: () => props.onClose() },
    ],
  }))

  const header = createMemo(() =>
    [
      counts().total > 0 ? `${counts().done}/${counts().total} done` : "",
      counts().running > 0 ? `${counts().running} running` : "",
      counts().waiting > 0 ? `${counts().waiting} waiting` : "",
      counts().blocked > 0 ? `${counts().blocked} blocked` : "",
      counts().failed > 0 ? `${counts().failed} failed` : "",
    ].filter(Boolean),
  )
  const hints = () =>
    [
      "↑↓ move",
      current()?.group ? "space collapse" : "",
      current()?.sessionID ? "⏎ open session" : "",
      props.input.presentation === "panel" ? "f fullscreen" : "",
      "esc close",
    ]
      .filter(Boolean)
      .join(SEP)

  return (
    <box
      width="100%"
      height="100%"
      flexDirection="column"
      backgroundColor={theme().background.base}
      paddingLeft={1}
      paddingRight={1}
      paddingTop={1}
      gap={1}
    >
      <Show
        when={run()}
        fallback={
          <box flexDirection="column" gap={1}>
            <text fg={theme().text.muted}>No workflow in this session</text>
            <text fg={theme().text.muted}>Start one from the palette; this panel stays optional.</text>
            <text fg={theme().text.muted}>esc close</text>
          </box>
        }
      >
        {(item) => (
          <>
            <box flexDirection="column" flexShrink={0}>
              <text wrapMode="none" truncate fg={theme().text.base}>
                <span style={{ fg: theme().text.muted }}>workflow{SEP}</span>
                <b>{item().workflow}</b>
                <span style={{ fg: tone(RUN_TONE[item().status]) }}> {item().status}</span>
              </text>
              <text wrapMode="none" truncate fg={theme().text.muted}>
                {freshnessLabel(context.connection.status(), updated(), now())}
                {header().length > 0 ? SEP : ""}
                {header().join(SEP)}
              </text>
              <Show when={item().error ?? item().reason}>
                {(why) => (
                  <text
                    wrapMode="word"
                    maxHeight={2}
                    fg={item().status === "failed" ? theme().text.feedback.error.base : theme().text.muted}
                  >
                    {lines(why(), 2).join(" ")}
                  </text>
                )}
              </Show>
            </box>
            <box flexGrow={1} minHeight={0} flexDirection="column">
              <Show
                when={rows().length > 0}
                fallback={
                  <text fg={theme().text.muted}>
                    {item().status === "queued" || item().status === "running"
                      ? "No steps recorded yet"
                      : "This run recorded no steps"}
                  </text>
                }
              >
                <For each={rows()}>
                  {(row, index) => {
                    const on = () => index() === at()
                    return (
                      <box
                        height={1}
                        flexDirection="row"
                        gap={1}
                        paddingLeft={row.depth * 2}
                        backgroundColor={on() ? theme().background.action.primary.focused : undefined}
                        onMouseUp={() => {
                          if (row.sessionID)
                            return context.ui.router.navigate({ type: "session", sessionID: row.sessionID })
                          setSelected(row.id)
                        }}
                      >
                        <text wrapMode="none" truncate flexGrow={1} minWidth={0}>
                          <span>{"  "}</span>
                          <span style={{ fg: tone(row.state) }}>
                            {row.state === "running" ? pulse() : STATE_GLYPH[row.state]}{" "}
                          </span>
                          <span
                            style={{
                              fg: on() ? theme().text.action.primary.focused : theme().text.base,
                              attributes: row.kind === "phase" ? TextAttributes.BOLD : undefined,
                            }}
                          >
                            {row.group ? `${collapsed().has(row.id) ? "▸" : "▾"} ` : ""}
                            {row.title}
                          </span>
                        </text>
                        <text
                          wrapMode="none"
                          truncate
                          flexShrink={1}
                          minWidth={0}
                          fg={row.error ? theme().text.feedback.error.base : theme().text.muted}
                        >
                          {row.kind === "phase" && row.group
                            ? `${row.groupDone ?? 0}/${row.groupTotal ?? 0}`
                            : rowMeta(row, now())}
                        </text>
                      </box>
                    )
                  }}
                </For>
              </Show>
            </box>
            <box flexDirection="column" flexShrink={0}>
              <Show when={current()}>{(row) => <PanelDetail context={context} row={row()} now={now()} />}</Show>
            </box>
            <text flexShrink={0} wrapMode="none" truncate fg={theme().text.muted}>
              {hints()}
            </text>
          </>
        )}
      </Show>
    </box>
  )
}

/** Read-only evidence for the selected row; never an action. */
function PanelDetail(props: { context: Context; row: PanelRow; now: number }) {
  const theme = () => props.context.theme
  return (
    <>
      <Show when={props.row.blockedBy.length > 0}>
        <text wrapMode="none" truncate fg={theme().text.feedback.warning.base}>
          blocked by {props.row.blockedBy.join(", ")}
        </text>
      </Show>
      <Show when={props.row.evidence}>
        {(evidence) => (
          <For each={lines(evidence(), 4)}>
            {(line) => (
              <text
                wrapMode="none"
                truncate
                fg={props.row.error ? theme().text.feedback.error.base : theme().text.muted}
              >
                {line}
              </text>
            )}
          </For>
        )}
      </Show>
      <Show when={quiet(props.row, props.now)}>
        <text wrapMode="none" truncate fg={theme().text.feedback.warning.base}>
          no update for {clock(props.now - props.row.updated)} — heuristic, not a failure
        </text>
      </Show>
    </>
  )
}
